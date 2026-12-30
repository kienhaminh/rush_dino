use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{Arc, OnceLock, RwLock},
};

pub use crate::tool_contract::{
    IntoToolOutput, JsonOutput, Tool, ToolCategory, ToolContext, ToolInvocation, ToolMetadata,
    ToolSource, TypedTool,
};
use rushdino_providers::types::ToolDefinition;

/// Implemented by the server, where channel membership and sender identity are verified.
#[async_trait::async_trait]
pub trait ChannelMemory: Send + Sync {
    async fn execute(
        &self,
        ctx: &ToolContext,
        args: serde_json::Value,
    ) -> rushdino_common::Result<String>;
}

/// Server-owned reads keep conversation membership and Space grants at the data boundary.
#[async_trait::async_trait]
pub trait ConversationReads: Send + Sync {
    async fn read(
        &self,
        ctx: &ToolContext,
        args: crate::tools::file_read::FileReadArgs,
    ) -> rushdino_common::Result<String>;
    async fn history(
        &self,
        ctx: &ToolContext,
        query: Option<String>,
        message_id: Option<String>,
        before_message_id: Option<String>,
    ) -> rushdino_common::Result<String>;
}

/// Registers a cohesive set of tools belonging to one [`ToolSource`] (built-ins, server core,
/// or an external MCP server).
pub trait ToolContributor: Send + Sync {
    fn source(&self) -> ToolSource;
    fn contribute(&self) -> Vec<Arc<dyn Tool>>;
    fn conversation_reads(&self) -> Option<Arc<dyn ConversationReads>> {
        None
    }
    fn channel_memory(&self) -> Option<Arc<dyn ChannelMemory>> {
        None
    }
}

pub struct ToolRegistry {
    pub(crate) plugins: PluginSelection,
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

/// Every turn, including an in-flight search, shares the workspace selection.
/// Standalone registries used without a workspace expose the tools they register.
#[derive(Clone, Default)]
pub(crate) struct PluginSelection(Option<Arc<RwLock<Vec<String>>>>);

impl PluginSelection {
    pub fn live(ids: Arc<RwLock<Vec<String>>>) -> Self {
        Self(Some(ids))
    }

    fn enabled(&self, id: &str) -> bool {
        self.0.as_ref().is_none_or(|ids| {
            ids.read()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .any(|item| item == id)
        })
    }

    pub fn allows(&self, name: &str) -> bool {
        rushdino_common::plugins::tool_plugin(name).is_none_or(|id| self.enabled(id))
    }
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self {
            entries: RwLock::new(BTreeMap::new()),
            plugins: PluginSelection::default(),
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

    pub fn plugin_enabled(&self, id: &str) -> bool {
        self.plugins.enabled(id)
    }

    pub fn is_disabled(&self, name: &str) -> bool {
        if !self.plugins.allows(name) {
            return true;
        }
        // A specialized entry point must respect the underlying tool’s disabled setting.
        self.disabled
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|disabled| {
                disabled == name
                    || matches!(
                        (name, disabled.as_str()),
                        ("background_process", "bash") | ("browser_user", "browser")
                    )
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
                | "build"
                | "codex_request_guide"
                | "generate_image"
                | "view_image"
                | "computer_use"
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

    /// Discover only this task's core tools. Build from the live registry so
    /// server tools added after session construction are included.
    pub(crate) fn for_task(&self, allowed: &[&str]) -> Self {
        let mut scoped = self.workspace().restricted_to(allowed);
        scoped.tools.retain(|tool| tool.metadata().source.is_core());
        scoped.workspace_catalog = !allowed.is_empty();
        scoped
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

    pub(crate) fn visible_tools(&self) -> impl Iterator<Item = &Arc<dyn Tool>> {
        self.tools.iter()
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
        scoped.plugins = registry.plugins.clone();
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
            },
        )
    }

    pub(crate) fn is_workspace_catalog(&self) -> bool {
        self.workspace_catalog
    }

    /// Narrow a turn snapshot without changing the dispatch registry.
    pub(crate) fn retain_tools(&mut self, keep: impl Fn(&dyn Tool) -> bool) {
        self.tools.retain(|tool| keep(tool.as_ref()));
        self.external = None;
        self.cached_base_defs.take();
    }

    /// Avoid cloning entire tool schemas merely to check memory dependencies.
    pub(crate) fn memory_tool_names(&self) -> Vec<String> {
        let mut names: Vec<_> = self.visible_tools().map(|t| t.name().to_owned()).collect();
        if let Some(registry) = &self.external {
            names.extend(
                registry
                    .enabled_external_tools()
                    .into_iter()
                    .map(|t| t.name().to_owned()),
            );
        }
        names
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
