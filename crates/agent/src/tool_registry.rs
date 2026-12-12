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
        }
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
        self.disabled
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|disabled| disabled == name)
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

    /// Drops tools of every MCP source not in `servers`; core sources stay.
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

    /// Every registered tool across all sources (core and MCP), deduplicated.
    pub fn all_registered_tools(&self) -> Vec<Arc<dyn Tool>> {
        let entries = self.entries.read().unwrap_or_else(|e| e.into_inner());
        dedup_tools(entries.values().flat_map(|tools| tools.iter().cloned()))
    }

    /// A tool the live configuration offers.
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

fn is_legacy_builtin(tool: &dyn Tool) -> bool {
    matches!(tool.metadata().source, ToolSource::BuiltIn)
        && matches!(
            tool.name(),
            "write" | "edit" | "glob" | "grep" | "background_process"
        )
}

fn tool_to_definition(tool: Arc<dyn Tool>) -> ToolDefinition {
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
}

impl SessionToolContext {
    pub fn new(tools: Vec<Arc<dyn Tool>>) -> Self {
        Self {
            tools,
            external: None,
            tool_metrics: None,
            cached_base_defs: OnceLock::new(),
            workspace_catalog: false,
        }
    }

    /// A context that also offers the registry's current external tools.
    pub fn with_external(tools: Vec<Arc<dyn Tool>>, registry: Arc<ToolRegistry>) -> Self {
        Self {
            tools,
            external: Some(registry),
            tool_metrics: None,
            cached_base_defs: OnceLock::new(),
            workspace_catalog: false,
        }
    }

    /// The normal workspace catalog: current core tools and live external sources.
    /// Legacy built-ins remain registered for explicit restricted and internal use.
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
        }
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
        self.tools
            .iter()
            .filter(|tool| !self.workspace_catalog || !is_legacy_builtin(tool.as_ref()))
    }

    fn tool_sources(&self) -> HashMap<String, (String, String)> {
        let external = self
            .external
            .as_ref()
            .map(|registry| registry.enabled_external_tools())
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
        scoped.background_process_available = self.tools.iter().any(|tool| {
            tool.name() == "background_process"
                && matches!(tool.metadata().source, ToolSource::BuiltIn)
                && !registry.is_disabled(tool.name())
        });
        let external = self
            .external
            .as_ref()
            .map(|registry| registry.enabled_external_tools())
            .unwrap_or_default();
        for tool in self.visible_tools().chain(&external) {
            if !registry.is_disabled(tool.name()) && scoped.get(tool.name()).is_none() {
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
            },
        )
    }

    /// Returns the tools available in this context.
    pub fn pool_tools(&self) -> &[Arc<dyn Tool>] {
        &self.tools
    }

    /// The prompt guides of this context's own tools, in tool-name order
    /// ([`Tool::prompt_guide`]).
    pub fn active_prompt_guides(&self) -> Vec<String> {
        let mut tools = dedup_tools(self.visible_tools().cloned());
        tools.sort_by(|a, b| a.name().cmp(b.name()));
        tools
            .iter()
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

    /// The definitions a turn with `ctx` offers the model: [`Self::active_definitions`] without
    /// the tools that leave themselves out of such a turn ([`Tool::offered`]).
    pub fn offered_definitions(&self, ctx: &ToolContext) -> Vec<ToolDefinition> {
        let withheld: HashSet<String> = dedup_tools(self.visible_tools().cloned())
            .into_iter()
            .filter(|tool| !tool.offered(ctx))
            .map(|tool| tool.name().to_owned())
            .collect();
        let mut defs = self.active_definitions();
        if !withheld.is_empty() {
            defs.retain(|def| !withheld.contains(def.name.as_str()));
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
