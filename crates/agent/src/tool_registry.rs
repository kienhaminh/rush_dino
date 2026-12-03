use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{Arc, RwLock},
};

pub use crate::tool_contract::{
    IntoToolOutput, JsonOutput, Tool, ToolAvailability, ToolCategory, ToolContext, ToolInvocation,
    ToolMetadata, ToolSource, TypedTool,
};
use rushdino_providers::types::ToolDefinition;

/// Registers a cohesive set of tools belonging to one [`ToolSource`] (built-ins, server core,
/// an enabled Space, or an external MCP server).
pub trait ToolContributor: Send + Sync {
    fn source(&self) -> ToolSource;
    fn contribute(&self) -> Vec<Arc<dyn Tool>>;
}

pub struct ToolRegistry {
    /// Registered tools grouped by [`ToolSource`]. `BTreeMap` iteration guarantees deterministic
    /// precedence: `BuiltIn` < `ServerCore` < `Space(_)` < `Mcp(_)`.
    entries: RwLock<BTreeMap<ToolSource, Vec<Arc<dyn Tool>>>>,
    /// Installed tools the live configuration leaves out.
    disabled: Arc<RwLock<Vec<String>>>,
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self {
            entries: RwLock::new(BTreeMap::new()),
            disabled: Arc::new(RwLock::new(Vec::new())),
        }
    }

    pub fn set_disabled(&self, names: Vec<String>) {
        *self.disabled.write().unwrap_or_else(|e| e.into_inner()) = names;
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
    }

    /// Removes all tools registered under `source`.
    pub fn remove_source(&self, source: &ToolSource) {
        self.entries
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(source);
    }

    /// Drops tools of every MCP source not in `servers`; core and Space sources stay.
    pub fn retain_mcp_sources(&self, servers: &[&str]) {
        self.entries
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|source, _| match source {
                ToolSource::Mcp(name) => servers.contains(&name.as_str()),
                _ => true,
            });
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

    /// External tools (`Space` and `Mcp`), deduplicated by name.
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

    /// Enabled external tools contributed by active Spaces (`ToolSource::Space`).
    pub fn enabled_space_tools(&self) -> Vec<Arc<dyn Tool>> {
        let space_tools: Vec<Arc<dyn Tool>> = {
            let entries = self.entries.read().unwrap_or_else(|e| e.into_inner());
            dedup_tools(
                entries
                    .iter()
                    .filter(|(source, _)| source.is_space())
                    .flat_map(|(_, tools)| tools.iter().cloned()),
            )
        };
        space_tools
            .into_iter()
            .filter(|tool| !self.is_disabled(tool.name()))
            .collect()
    }

    /// Every registered tool across all sources (core, Spaces, and MCP), deduplicated.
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
        self.all_registered_tools()
            .into_iter()
            .map(|tool| ToolDefinition {
                name: tool.name().to_owned(),
                description: tool.description().to_owned(),
                parameters: tool.parameters(),
            })
            .collect()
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

/// Parse a teammate's comma-separated `tools` field.
pub fn parse_tool_list(tools: &Option<String>) -> Vec<String> {
    tools
        .as_deref()
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Deduplicates tools by name while preserving first-wins priority order.
fn dedup_tools<I: IntoIterator<Item = Arc<dyn Tool>>>(iter: I) -> Vec<Arc<dyn Tool>> {
    let mut seen = HashSet::new();
    iter.into_iter()
        .filter(|tool| seen.insert(tool.name().to_owned()))
        .collect()
}

pub struct SessionToolContext {
    tools: Vec<Arc<dyn Tool>>,
    external: Option<Arc<ToolRegistry>>,
    tool_metrics: Option<Arc<crate::tool_call_metrics::ToolCallMetricsStore>>,
}

impl SessionToolContext {
    pub fn new(tools: Vec<Arc<dyn Tool>>) -> Self {
        Self {
            tools,
            external: None,
            tool_metrics: None,
        }
    }

    /// A context that also offers the registry's current external tools.
    pub fn with_external(tools: Vec<Arc<dyn Tool>>, registry: Arc<ToolRegistry>) -> Self {
        Self {
            tools,
            external: Some(registry),
            tool_metrics: None,
        }
    }

    /// Main's harness: all `BaseBot` and `FullWorkspace` tools plus live enabled external tools.
    pub fn for_main(&self) -> Self {
        Self {
            tools: dedup_tools(
                self.tools
                    .iter()
                    .filter(|tool| {
                        matches!(
                            tool.metadata().availability,
                            ToolAvailability::BaseBot | ToolAvailability::FullWorkspace
                        )
                    })
                    .cloned(),
            ),
            external: self.external.clone(),
            tool_metrics: self.tool_metrics.clone(),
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

    fn tool_sources(&self) -> HashMap<String, (String, String)> {
        let external = self
            .external
            .as_ref()
            .map(|registry| registry.enabled_external_tools())
            .unwrap_or_default();
        dedup_tools(self.tools.iter().cloned().chain(external))
            .into_iter()
            .map(|tool| {
                let source = tool.metadata().source.source_label().to_owned();
                (tool.name().to_owned(), (tool.description().to_owned(), source))
            })
            .collect()
    }

    pub fn for_teammate(&self, allowed: &[&str]) -> Self {
        let no_tools = !allowed.is_empty() && allowed.iter().all(|name| name.starts_with("__"));
        let unrestricted = allowed.is_empty();
        let mut tools: Vec<Arc<dyn Tool>> = self
            .tools
            .iter()
            .filter(|tool| {
                if no_tools {
                    return false;
                }
                match tool.metadata().availability {
                    ToolAvailability::BaseBot => true,
                    ToolAvailability::FullWorkspace => unrestricted || allowed.contains(&tool.name()),
                    ToolAvailability::Contextual => false,
                }
            })
            .cloned()
            .collect();
        if let Some(external) = &self.external {
            if !no_tools {
                tools.extend(external.enabled_space_tools());
                for tool in external.enabled_external_tools() {
                    if unrestricted || allowed.contains(&tool.name()) {
                        tools.push(tool);
                    }
                }
            }
        }
        Self {
            tools: dedup_tools(tools),
            external: None,
            tool_metrics: self.tool_metrics.clone(),
        }
    }

    /// The turn's registry: this context's tools the live configuration still offers.
    pub fn for_turn(&self, registry: &ToolRegistry) -> (ToolRegistry, Self) {
        let mut scoped = ToolRegistry::new();
        scoped.disabled = registry.disabled.clone();
        let external = self
            .external
            .as_ref()
            .map(|registry| registry.enabled_external_tools())
            .unwrap_or_default();
        for tool in self.tools.iter().chain(&external) {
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
            },
        )
    }

    /// Returns the tools available in this context.
    pub fn pool_tools(&self) -> &[Arc<dyn Tool>] {
        &self.tools
    }

    /// Definitions exposed to the model, sorted by name.
    pub fn active_definitions(&self) -> Vec<ToolDefinition> {
        let external = self
            .external
            .as_ref()
            .map(|registry| registry.enabled_external_tools())
            .unwrap_or_default();
        let mut defs: Vec<ToolDefinition> = dedup_tools(self.tools.iter().cloned().chain(external))
            .into_iter()
            .map(|t| ToolDefinition {
                name: t.name().to_owned(),
                description: t.description().to_owned(),
                parameters: t.parameters(),
            })
            .collect();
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
