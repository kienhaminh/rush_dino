use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{Arc, OnceLock, RwLock},
};

pub use crate::tool_contract::{
    IntoToolOutput, JsonOutput, Tool, ToolCategory, ToolContext, ToolInvocation, ToolMetadata,
    ToolSource, TypedTool,
};
use rushdino_providers::types::ToolDefinition;

/// Registers a cohesive set of tools belonging to one [`ToolSource`] (built-ins, server core,
/// or an external MCP server).
pub trait ToolContributor: Send + Sync {
    fn source(&self) -> ToolSource;
    fn contribute(&self) -> Vec<Arc<dyn Tool>>;
}

pub struct ToolRegistry {
    /// Registered tools grouped by [`ToolSource`]. `BTreeMap` iteration guarantees deterministic
    /// precedence: `BuiltIn` < `ServerCore` < `Mcp(_)`.
    entries: RwLock<BTreeMap<ToolSource, Vec<Arc<dyn Tool>>>>,
    /// Whether this scoped turn can use the background process facility through bash.
    background_process_available: bool,
    /// Installed tools the live configuration leaves out.
    disabled: Arc<RwLock<Vec<String>>>,
    /// Cached full definitions, invalidated whenever entries or disabled tools change.
    cached_defs: RwLock<Option<Vec<ToolDefinition>>>,
    /// Cached enabled external definitions, invalidated whenever entries or disabled tools change.
    cached_external_defs: RwLock<Option<Vec<ToolDefinition>>>,
    /// Recent calls of turns working in a Space folder, shared by every turn's registry.
    activity: Arc<crate::tool_activity::ToolActivityLog>,
    /// The repository notes bots were given, shared by every turn's registry.
    repo_context: Arc<crate::repo_context::RepoContextNotes>,
    /// Unified runtime registry (`Cloud Sandbox` + connected devices), shared by every turn's registry.
    runtimes: Arc<crate::runtime_registry::RuntimeRegistry>,
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self {
            entries: RwLock::new(BTreeMap::new()),
            background_process_available: false,
            disabled: Arc::new(RwLock::new(Vec::new())),
            cached_defs: RwLock::new(None),
            cached_external_defs: RwLock::new(None),
            activity: Arc::new(crate::tool_activity::ToolActivityLog::new()),
            repo_context: Arc::new(crate::repo_context::RepoContextNotes::new()),
            runtimes: Arc::new(crate::runtime_registry::RuntimeRegistry::new()),
        }
    }

    /// Unified registry of execution runtimes (`Cloud Sandbox` and connected devices).
    pub fn runtimes(&self) -> &Arc<crate::runtime_registry::RuntimeRegistry> {
        &self.runtimes
    }

    /// Whether this turn has the enabled background process facility.
    pub fn background_process_available(&self) -> bool {
        self.background_process_available && !self.is_disabled("background_process")
    }

    /// The repository context a tool result carries the first time a bot reaches into a git
    /// repository in a conversation.
    pub fn repo_context(&self) -> &Arc<crate::repo_context::RepoContextNotes> {
        &self.repo_context
    }

    /// Recent calls of turns working in a Space folder (a file window's bot cursors).
    pub fn activity(&self) -> &Arc<crate::tool_activity::ToolActivityLog> {
        &self.activity
    }

    fn invalidate_caches(&self) {
        *self.cached_defs.write().unwrap_or_else(|e| e.into_inner()) = None;
        *self
            .cached_external_defs
            .write()
            .unwrap_or_else(|e| e.into_inner()) = None;
    }

    pub fn set_disabled(&self, names: Vec<String>) {
        *self.disabled.write().unwrap_or_else(|e| e.into_inner()) = names;
        self.invalidate_caches();
    }

    pub fn is_disabled(&self, name: &str) -> bool {
        // Background starts execute shell commands and must not bypass a disabled bash.
        self.disabled
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|disabled| {
                disabled == name || (name == "background_process" && disabled == "bash")
            })
    }

    /// Registers all tools from `contributor`, replacing any previous entries for its source.
    pub fn register_contributor(&self, contributor: &dyn ToolContributor) {
        self.replace_source(contributor.source(), contributor.contribute());
    }

    /// Replaces the tools provided by `source`. Passing an empty vector clears `source`.
    pub fn replace_source(&self, source: ToolSource, tools: Vec<Arc<dyn Tool>>) {
        let mut entries = self.entries.write().unwrap_or_else(|e| e.into_inner());
        if tools.is_empty() {
            entries.remove(&source);
        } else {
            entries.insert(source, tools);
        }
        drop(entries);
        self.invalidate_caches();
    }

    /// Replaces the tools provided by `client_id`. Passing an empty vector clears it.
    pub fn replace_client_tools(&self, client_id: impl Into<String>, tools: Vec<Arc<dyn Tool>>) {
        self.replace_source(ToolSource::Client(client_id.into()), tools);
    }

    /// Removes all tools registered for `client_id`.
    pub fn remove_client(&self, client_id: &str) {
        self.replace_source(ToolSource::Client(client_id.to_owned()), Vec::new());
    }

    /// Drops tools of every MCP source not in `servers`; core and client sources stay.
    pub fn retain_mcp_sources(&self, servers: &[&str]) {
        self.entries
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|source, _| match source {
                ToolSource::Mcp(name) => servers.contains(&name.as_str()),
                _ => true,
            });
        self.invalidate_caches();
    }

    pub fn register<T: Tool + 'static>(&self, tool: T) {
        self.insert(Arc::new(tool));
    }

    pub fn insert(&self, tool: Arc<dyn Tool>) {
        let source = tool.metadata().source;
        let name = tool.name().to_owned();
        let mut entries = self.entries.write().unwrap_or_else(|e| e.into_inner());
        let bucket = entries.entry(source).or_default();
        if let Some(existing) = bucket.iter_mut().find(|existing| existing.name() == name) {
            *existing = tool;
        } else {
            bucket.push(tool);
        }
        drop(entries);
        self.invalidate_caches();
    }

    /// Core tools (`BuiltIn` and `ServerCore`), deduplicated by name.
    pub fn all_tools(&self) -> Vec<Arc<dyn Tool>> {
        let entries = self.entries.read().unwrap_or_else(|e| e.into_inner());
        dedup_tools(
            entries
                .iter()
                .filter(|(source, _)| source.is_core())
                .flat_map(|(_, tools)| tools.iter().cloned()),
        )
    }

    pub fn enabled_tools(&self) -> Vec<Arc<dyn Tool>> {
        self.all_tools()
            .into_iter()
            .filter(|tool| !self.is_disabled(tool.name()))
            .collect()
    }

    /// External tools (`Mcp`), deduplicated by name.
    pub fn external_tools(&self) -> Vec<Arc<dyn Tool>> {
        let entries = self.entries.read().unwrap_or_else(|e| e.into_inner());
        dedup_tools(
            entries
                .iter()
                .filter(|(source, _)| source.is_external())
                .flat_map(|(_, tools)| tools.iter().cloned()),
        )
    }

    /// External tools the live configuration offers.
    pub fn enabled_external_tools(&self) -> Vec<Arc<dyn Tool>> {
        self.external_tools()
            .into_iter()
            .filter(|tool| !self.is_disabled(tool.name()))
            .collect()
    }

    /// Dynamic tools (`Mcp` and connected `Client`), deduplicated by name.
    pub fn dynamic_tools(&self) -> Vec<Arc<dyn Tool>> {
        let entries = self.entries.read().unwrap_or_else(|e| e.into_inner());
        dedup_tools(
            entries
                .iter()
                .filter(|(source, _)| source.is_dynamic())
                .flat_map(|(_, tools)| tools.iter().cloned()),
        )
    }

    /// Dynamic tools (`Mcp` and connected `Client`) the live configuration offers.
    pub fn enabled_dynamic_tools(&self) -> Vec<Arc<dyn Tool>> {
        self.dynamic_tools()
            .into_iter()
            .filter(|tool| !self.is_disabled(tool.name()))
            .collect()
    }

    /// Dynamic tools (`Mcp` and connected `Client`) the live configuration offers, keeping each
    /// source bucket intact so overlapping tools from multiple connected devices remain addressable.
    fn enabled_dynamic_tools_unmerged(&self) -> Vec<Arc<dyn Tool>> {
        let entries = self.entries.read().unwrap_or_else(|e| e.into_inner());
        entries
            .iter()
            .filter(|(source, _)| source.is_dynamic())
            .flat_map(|(_, tools)| tools.iter().cloned())
            .filter(|tool| !self.is_disabled(tool.name()))
            .collect()
    }

    /// Every registered tool across all sources (core, MCP, and client), deduplicated.
    pub fn all_registered_tools(&self) -> Vec<Arc<dyn Tool>> {
        let entries = self.entries.read().unwrap_or_else(|e| e.into_inner());
        dedup_tools(entries.values().flat_map(|tools| tools.iter().cloned()))
    }

    /// A tool the live configuration offers (first-wins across `ToolSource` priority).
    pub fn get(&self, name: &str) -> Option<Arc<dyn Tool>> {
        if self.is_disabled(name) {
            return None;
        }
        let entries = self.entries.read().unwrap_or_else(|e| e.into_inner());
        entries
            .values()
            .flat_map(|tools| tools.iter())
            .find(|tool| tool.name() == name)
            .cloned()
    }

    /// Cloud-side provider (`BuiltIn`, `ServerCore`, `Mcp`) for `name`, if enabled.
    pub fn get_cloud(&self, name: &str) -> Option<Arc<dyn Tool>> {
        if self.is_disabled(name) {
            return None;
        }
        let entries = self.entries.read().unwrap_or_else(|e| e.into_inner());
        entries
            .iter()
            .filter(|(source, _)| !source.is_client())
            .flat_map(|(_, tools)| tools.iter())
            .find(|tool| tool.name() == name)
            .cloned()
    }

    /// Client-side provider (`ToolSource::Client`) for `name`, optionally pinned to `device_id`.
    pub fn get_client(&self, name: &str, device_id: Option<&str>) -> Option<Arc<dyn Tool>> {
        if self.is_disabled(name) {
            return None;
        }
        let entries = self.entries.read().unwrap_or_else(|e| e.into_inner());
        entries
            .iter()
            .filter(|(source, _)| match (source, device_id) {
                (ToolSource::Client(id), Some(target)) => id == target,
                (ToolSource::Client(_), None) => true,
                _ => false,
            })
            .flat_map(|(_, tools)| tools.iter())
            .find(|tool| tool.name() == name)
            .cloned()
    }

    /// Every installed built-in, server-core, and external tool definition.
    pub fn definitions(&self) -> Vec<ToolDefinition> {
        if let Some(cached) = self
            .cached_defs
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            return cached.clone();
        }
        let defs: Vec<ToolDefinition> = self
            .all_registered_tools()
            .into_iter()
            .map(tool_to_definition)
            .collect();
        *self.cached_defs.write().unwrap_or_else(|e| e.into_inner()) = Some(defs.clone());
        defs
    }

    /// Enabled external tool definitions, cached until tools or disabled list change.
    pub fn enabled_external_definitions(&self) -> Vec<ToolDefinition> {
        if let Some(cached) = self
            .cached_external_defs
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            return cached.clone();
        }
        let defs: Vec<ToolDefinition> = self
            .enabled_external_tools()
            .into_iter()
            .map(tool_to_definition)
            .collect();
        *self
            .cached_external_defs
            .write()
            .unwrap_or_else(|e| e.into_inner()) = Some(defs.clone());
        defs
    }

    pub fn names(&self) -> Vec<String> {
        self.all_tools()
            .into_iter()
            .map(|tool| tool.name().to_owned())
            .collect()
    }
}

impl Default for ToolRegistry {
    fn default() -> Self {
        Self::new()
    }
}

/// Deduplicates tools by name while preserving first-wins priority order.
fn dedup_tools<I: IntoIterator<Item = Arc<dyn Tool>>>(iter: I) -> Vec<Arc<dyn Tool>> {
    let mut seen = HashSet::new();
    iter.into_iter()
        .filter(|tool| seen.insert(tool.name().to_owned()))
        .collect()
}

pub(crate) fn is_workspace_work_tool(tool: &dyn Tool) -> bool {
    matches!(tool.metadata().source, ToolSource::BuiltIn)
        && matches!(tool.name(), "write" | "edit" | "glob" | "grep")
}

/// File chats must never fall back to a bot's backend working directory. `bash` runs there in a
/// folder of its own ([`crate::tools::bash`]), for checks.
pub(crate) fn unavailable_in_space(space: &crate::space_binding::SpaceBinding, name: &str) -> bool {
    match space {
        crate::space_binding::SpaceBinding::DesktopSpace { .. } => matches!(
            name,
            "background_process"
                | "glob"
                | "grep"
                | "git_remote"
                | "github"
                | "build"
                | "codex_request_guide"
                | "generate_image"
                | "view_image"
                | "preview_html"
                | "runtime"
        ),
        crate::space_binding::SpaceBinding::LegacyPinnedFolder { .. }
        | crate::space_binding::SpaceBinding::None => false,
    }
}

pub(crate) fn tool_to_definition(tool: Arc<dyn Tool>) -> ToolDefinition {
    ToolDefinition {
        name: tool.name().to_owned(),
        description: tool.description().to_owned(),
        parameters: tool.parameters(),
    }
}

pub struct SessionToolContext {
    tools: Vec<Arc<dyn Tool>>,
    external: Option<Arc<ToolRegistry>>,
    tool_metrics: Option<Arc<crate::tool_call_metrics::ToolCallMetricsStore>>,
    cached_base_defs: OnceLock<Vec<ToolDefinition>>,
    workspace_catalog: bool,
    group_operator: bool,
    at_hand: Vec<&'static str>,
    activity: Option<Arc<crate::tool_activity::ToolActivityLog>>,
}

impl SessionToolContext {
    pub fn new(tools: Vec<Arc<dyn Tool>>) -> Self {
        Self {
            tools,
            external: None,
            tool_metrics: None,
            cached_base_defs: OnceLock::new(),
            workspace_catalog: false,
            group_operator: false,
            at_hand: Vec::new(),
            activity: None,
        }
    }

    /// A context that also offers the registry's current external tools.
    pub fn with_external(tools: Vec<Arc<dyn Tool>>, registry: Arc<ToolRegistry>) -> Self {
        let activity = Some(registry.activity().clone());
        Self {
            tools,
            external: Some(registry),
            tool_metrics: None,
            cached_base_defs: OnceLock::new(),
            workspace_catalog: false,
            group_operator: false,
            at_hand: Vec::new(),
            activity,
        }
    }

    /// The normal workspace catalog: current core tools and live external sources.
    pub fn workspace(&self) -> Self {
        let tools = self
            .external
            .as_ref()
            .map_or_else(|| self.tools.clone(), |registry| registry.enabled_tools());
        Self {
            tools: dedup_tools(tools),
            external: self.external.clone(),
            tool_metrics: self.tool_metrics.clone(),
            cached_base_defs: OnceLock::new(),
            workspace_catalog: true,
            group_operator: false,
            at_hand: Vec::new(),
            activity: self.activity.clone(),
        }
    }

    pub fn activity(&self) -> Option<&crate::tool_activity::ToolActivityLog> {
        self.activity.as_deref()
    }

    /// Pre-loads specific deferred tools for this turn so the model skips a `tool_search` hop.
    pub fn with_at_hand(mut self, names: &[&'static str]) -> Self {
        for &name in names {
            if !self.at_hand.contains(&name) {
                self.at_hand.push(name);
            }
        }
        self
    }

    /// Creates a context with only the named built-in tools and no external tools or tool
    /// evaluation.
    pub fn restricted_to(&self, allowed: &[&str]) -> Self {
        Self {
            tools: self
                .tools
                .iter()
                .filter(|tool| allowed.contains(&tool.name()))
                .cloned()
                .collect(),
            external: None,
            tool_metrics: None,
            cached_base_defs: OnceLock::new(),
            workspace_catalog: false,
            group_operator: false,
            at_hand: Vec::new(),
            activity: self.activity.clone(),
        }
    }

    /// Creates a context without the named tools and with dynamic tool discovery disabled.
    pub fn excluding(&self, denied: &[&str]) -> Self {
        Self {
            tools: self
                .tools
                .iter()
                .filter(|tool| !denied.contains(&tool.name()))
                .cloned()
                .collect(),
            external: None,
            tool_metrics: self.tool_metrics.clone(),
            cached_base_defs: OnceLock::new(),
            workspace_catalog: false,
            group_operator: false,
            at_hand: Vec::new(),
            activity: self.activity.clone(),
        }
    }

    pub fn with_tool_metrics(
        mut self,
        store: Arc<crate::tool_call_metrics::ToolCallMetricsStore>,
    ) -> Self {
        self.tool_metrics = Some(store);
        self
    }

    pub(crate) fn inherit_tool_metrics(mut self, source: &Self) -> Self {
        self.tool_metrics = source.tool_metrics.clone();
        self
    }

    pub(crate) fn secret_redactor(&self) -> Option<Arc<rushdino_security::SecretRedactor>> {
        self.tool_metrics
            .as_ref()
            .map(|store| store.secret_redactor())
    }

    pub(crate) fn tool_observer(
        &self,
        task: &str,
        provider: &rushdino_providers::Provider,
        config: &crate::engine::AgentConfig,
        trace: Option<&Arc<crate::tracing::TraceContext>>,
        execution: Option<&crate::runtime_context::ToolExecutionContext>,
    ) -> Option<crate::tool_call_metrics::ToolCallObserver> {
        let agent_id = trace
            .and_then(|trace| trace.attribution.agent_id.clone())
            .or_else(|| {
                execution
                    .map(|context| context.actor_id.clone())
                    .filter(|id| !id.is_empty())
            })
            .unwrap_or_else(|| "unknown".to_owned());
        let tools = self.tool_sources();
        Some(crate::tool_call_metrics::ToolCallObserver {
            store: self.tool_metrics.clone()?,
            task: task.to_owned(),
            trace_id: trace.map(|trace| trace.trace_id.clone()),
            conversation_id: trace
                .and_then(|trace| trace.attribution.conversation_id.clone())
                .or_else(|| execution.and_then(|context| context.conversation_id.clone())),
            agent_id,
            provider: provider.label().to_owned(),
            model: config
                .model_override
                .clone()
                .unwrap_or_else(|| provider.model().to_owned()),
            tools,
            repeats: Arc::new(std::sync::Mutex::new(HashMap::new())),
        })
    }

    pub(crate) fn refresh_tool_observer(
        &self,
        observer: &mut crate::tool_call_metrics::ToolCallObserver,
    ) {
        observer.tools = self.tool_sources();
    }

    fn visible_tools(&self) -> impl Iterator<Item = &Arc<dyn Tool>> {
        self.tools.iter()
    }

    pub(crate) fn has_workspace_tool(&self, name: &str) -> bool {
        self.workspace_catalog
            && self.visible_tools().any(|tool| {
                tool.name() == name && matches!(tool.metadata().source, ToolSource::BuiltIn)
            })
    }

    fn tool_sources(&self) -> HashMap<String, (String, String)> {
        let external = self
            .external
            .as_ref()
            .map(|registry| registry.enabled_dynamic_tools())
            .unwrap_or_default();
        dedup_tools(self.visible_tools().cloned().chain(external))
            .into_iter()
            .map(|tool| {
                let source = tool.metadata().source.source_label().to_owned();
                (
                    tool.name().to_owned(),
                    (tool.description().to_owned(), source),
                )
            })
            .collect()
    }

    /// The turn's registry: this context's tools the live configuration still offers.
    pub fn for_turn(&self, registry: &ToolRegistry) -> (ToolRegistry, Self) {
        let mut scoped = ToolRegistry::new();
        scoped.disabled = registry.disabled.clone();
        scoped.activity = registry.activity.clone();
        scoped.repo_context = registry.repo_context.clone();
        scoped.runtimes = registry.runtimes.clone();
        scoped.background_process_available = self.tools.iter().any(|tool| {
            tool.name() == "bash"
                && matches!(tool.metadata().source, ToolSource::BuiltIn)
                && !registry.is_disabled("bash")
        }) && !registry.is_disabled("background_process");
        let external = self
            .external
            .as_ref()
            .map(|registry| registry.enabled_dynamic_tools_unmerged())
            .unwrap_or_default();
        for tool in self.visible_tools().chain(&external) {
            if !registry.is_disabled(tool.name()) {
                scoped.insert(tool.clone());
            }
        }
        let tools = scoped.all_registered_tools();
        (
            scoped,
            Self {
                tools,
                external: None,
                tool_metrics: self.tool_metrics.clone(),
                cached_base_defs: OnceLock::new(),
                workspace_catalog: self.workspace_catalog,
                group_operator: false,
                at_hand: self.at_hand.clone(),
                activity: Some(registry.activity().clone()),
            },
        )
    }

    /// Snapshot visibility once per run. Keep dispatch independent of the prompt:
    /// stale calls, even from an earlier turn, must still pass live action review.
    pub(crate) async fn for_audience(mut self, ctx: &ToolContext) -> Self {
        let channel = crate::channel_turn::channel_of_context(ctx);
        let card = ctx.telegram_card_dm_id.is_some();
        if channel.is_some() || card {
            let operator = match channel.as_deref() {
                Some(id) if !card && ctx.channel_group => {
                    crate::action_origin::channel_request_is_from_operator(ctx, id).await
                }
                _ => false,
            };
            self.group_operator = operator;
            self.tools
                .retain(|t| crate::action_review::visible_outside(t.as_ref(), operator, card));
            self.external = None;
            self.cached_base_defs.take();
        }
        self
    }

    /// The prompt guides of this context's own tools, in tool-name order
    /// ([`Tool::prompt_guide`]).
    pub fn active_prompt_guides(&self, space: &crate::space_binding::SpaceBinding) -> Vec<String> {
        let mut tools = dedup_tools(
            self.visible_tools()
                .filter(|tool| !unavailable_in_space(space, tool.name()))
                .filter(|tool| !self.workspace_catalog || !is_workspace_work_tool(tool.as_ref()))
                .cloned(),
        );
        tools.sort_by(|a, b| a.name().cmp(b.name()));
        tools
            .iter()
            // There bash is only for checks ([`crate::tools::bash::for_file_chat`]).
            .filter(|tool| !(space.is_desktop_space() && tool.name() == "bash"))
            .filter_map(|tool| tool.prompt_guide().map(str::to_owned))
            .collect()
    }

    /// Definitions of this context's tools and the enabled external ones, sorted by name.
    pub fn active_definitions(&self) -> Vec<ToolDefinition> {
        let base_defs = self.cached_base_defs.get_or_init(|| {
            let mut defs: Vec<ToolDefinition> = dedup_tools(self.visible_tools().cloned())
                .into_iter()
                .map(tool_to_definition)
                .collect();
            defs.sort_by(|a, b| a.name.cmp(&b.name));
            defs
        });
        let Some(external) = self.external.as_ref() else {
            return base_defs.clone();
        };
        let ext_defs = external.enabled_external_definitions();
        if ext_defs.is_empty() {
            return base_defs.clone();
        }
        let mut seen: HashSet<String> = base_defs.iter().map(|d| d.name.clone()).collect();
        let mut defs = base_defs.clone();
        for def in ext_defs {
            if seen.insert(def.name.clone()) {
                defs.push(def);
            }
        }
        defs.sort_by(|a, b| a.name.cmp(&b.name));
        defs
    }

    /// Interactive workspace chats can fetch more schemas between model calls.
    /// Outside chats and fixed review scopes keep their tailored menus.
    pub(crate) fn turn_tools(
        &self,
        ctx: &ToolContext,
        registry: &ToolRegistry,
    ) -> crate::tool_search::TurnTools {
        let discover = self.workspace_catalog
            && ctx.telegram_card_dm_id.is_none()
            && crate::channel_turn::channel_of_context(ctx).is_none();
        let mut at_hand = self.at_hand.clone();
        if ctx
            .conversation_id
            .as_deref()
            .is_some_and(|id| crate::groups::wakes::group_of_conversation(id).is_some())
        {
            at_hand.push("group_chat");
        }
        if ctx.is_desktop_space() {
            at_hand.push("space");
        }
        crate::tool_search::TurnTools::new(
            self.offered_definitions(ctx),
            registry,
            discover,
            &at_hand,
        )
    }

    /// The definitions a turn with `ctx` offers the model: [`Self::active_definitions`] without
    /// the tools that leave themselves out of such a turn ([`Tool::offered`]).
    pub fn offered_definitions(&self, ctx: &ToolContext) -> Vec<ToolDefinition> {
        let withheld: HashSet<String> = dedup_tools(self.visible_tools().cloned())
            .into_iter()
            .filter(|tool| {
                !tool.offered(ctx) || unavailable_in_space(&ctx.space_binding, tool.name())
            })
            .map(|tool| tool.name().to_owned())
            .collect();
        let mut defs = self.active_definitions();
        if !withheld.is_empty() {
            defs.retain(|def| !withheld.contains(def.name.as_str()));
        }
        if crate::team_ops::is_peer_operator_turn(ctx) {
            if let Some(bots) = defs.iter_mut().find(|d| d.name == "manage_bots") {
                crate::tools::manage_bots::peer_actions(bots);
            }
        } else if !crate::team_ops::is_main_operator_turn(ctx) {
            if let Some(bots) = defs.iter_mut().find(|d| d.name == "manage_bots") {
                crate::tools::manage_bots::roster_actions(bots);
            }
        }
        if ctx.is_desktop_space() {
            if let Some(shell) = defs.iter_mut().find(|t| t.name == "bash") {
                crate::tools::bash::for_file_chat(shell);
            }
        }
        let outside = ctx.telegram_card_dm_id.is_some()
            || crate::channel_turn::channel_of_context(ctx).is_some();
        // The shared channel prompt omits private tool guides. Keep the Git
        // safeguards with the shell when this specific sender may use it.
        if self.group_operator {
            if let Some(shell) = defs.iter_mut().find(|t| t.name == "bash") {
                if let Some(guide) = self
                    .visible_tools()
                    .find(|t| t.name() == "bash")
                    .and_then(|t| t.prompt_guide())
                {
                    shell.description.push('\n');
                    shell.description.push_str(guide);
                }
            }
        }
        if let Some(send) = defs.iter_mut().find(|t| t.name == "channel_send") {
            let direct = ctx.telegram_card_dm_id.is_none() && ctx.delegation_depth == 0;
            let paired_dm = ctx
                .operator_chat_id
                .as_deref()
                .is_some_and(|id| crate::operator_chat::is_dm(&ctx.actor_id, id));
            if let Some(fields) = send.parameters["properties"].as_object_mut() {
                if outside {
                    fields.remove("list_channels");
                    fields.remove("channel_id");
                }
                if !self.group_operator {
                    fields.remove("pin_message_id");
                    fields.remove("unpin_message_id");
                }
                if !direct || !ctx.channel_group || ctx.channel_receipt_id.is_none() {
                    fields.remove("poll_options");
                    fields.remove("react_emoji");
                }
                if !direct || !outside || ctx.channel_receipt_id.is_none() {
                    fields.remove("next_bot_id");
                }
                if !direct || !(outside || paired_dm) {
                    fields.remove("deliver_now");
                    fields.remove("reply_to_message_id");
                    fields.remove("edit_message_id");
                }
            }
        }
        if crate::channel_turn::serves_telegram(ctx) {
            // Telegram shows plain text; `render_ui` already leaves itself out.
            if let Some(send) = defs.iter_mut().find(|t| t.name == "send_user") {
                if let Some(fields) = send.parameters["properties"].as_object_mut() {
                    fields.remove("ui");
                }
            }
        }
        if outside {
            if let Some(memory) = defs.iter_mut().find(|t| t.name == "memory") {
                let outside = &crate::tool_catalog::MEMORY_OUTSIDE;
                memory.description = outside.description.into();
                memory.parameters = outside.parameters.clone();
            }
        }
        defs
    }
}

#[cfg(test)]
#[path = "tool_registry_session_ctx_tests.rs"]
mod session_ctx_tests;

#[cfg(test)]
#[path = "tool_registry_skill_tests.rs"]
mod skill_tests;

#[cfg(test)]
mod multi_device_tests {
    use super::*;
    use crate::client_gateway::{build_client_tools, ClientGateway};
    use rushdino_client_rpc::RemoteToolSpec;
    use serde_json::json;
    use std::time::Duration;

    struct DummyGw;

    #[async_trait::async_trait]
    impl ClientGateway for DummyGw {
        async fn invoke_tool(
            &self,
            _: &str,
            _: &str,
            _: serde_json::Value,
            _: Option<Duration>,
        ) -> rushdino_common::Result<serde_json::Value> {
            Ok(json!("ok"))
        }
    }

    #[test]
    fn for_turn_preserves_overlapping_tools_from_multiple_connected_devices() {
        let registry = Arc::new(ToolRegistry::new());
        let gw: Arc<dyn ClientGateway> = Arc::new(DummyGw);
        let bash_spec = RemoteToolSpec {
            name: "bash".into(),
            description: "local bash".into(),
            parameters: json!({"type": "object"}),
            category: Some("runtime".into()),
            concurrency_safe: false,
            timeout_secs: Some(30),
        };
        registry.replace_client_tools(
            "dev-a",
            build_client_tools("dev-a", vec![bash_spec.clone()], gw.clone()),
        );
        registry.replace_client_tools("dev-b", build_client_tools("dev-b", vec![bash_spec], gw));

        let session = SessionToolContext::with_external(Vec::new(), registry.clone());
        let (scoped, _) = session.for_turn(&registry);

        assert!(scoped.get_client("bash", Some("dev-a")).is_some());
        assert!(scoped.get_client("bash", Some("dev-b")).is_some());
    }
}
