use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, RwLock},
    time::Duration,
};

use async_trait::async_trait;
use serde_json::Value;

use rushdino_common::Result;
use rushdino_providers::types::ToolDefinition;

#[async_trait]
pub trait Tool: Send + Sync {
    fn name(&self) -> &str;
    fn description(&self) -> &str;
    fn parameters(&self) -> Value;
    /// Maximum number of times this tool may be called within a single react
    /// loop (one user turn). `None` means unlimited. When the limit is reached
    /// the react loop returns a guidance message instead of executing the tool.
    fn max_calls_per_turn(&self) -> Option<usize> {
        None
    }
    /// Only reads, so it may run alongside other such calls from the same
    /// response; any other call runs alone, in the order the model made it.
    fn concurrency_safe(&self) -> bool {
        false
    }
    /// Longest one call may run before it fails as `timeout`; `None` lets it
    /// run until it returns.
    fn timeout(&self) -> Option<Duration> {
        None
    }
    async fn execute(&self, args: Value) -> Result<String>;
}

pub struct ToolRegistry {
    tools: RwLock<HashMap<String, Arc<dyn Tool>>>,
    /// Tools discovered at runtime (MCP servers), keyed by source.
    external: RwLock<BTreeMap<String, Vec<Arc<dyn Tool>>>>,
    /// Installed tools the live configuration leaves out.
    disabled: Arc<RwLock<Vec<String>>>,
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self {
            tools: RwLock::new(HashMap::new()),
            external: RwLock::new(BTreeMap::new()),
            disabled: Arc::new(RwLock::new(Vec::new())),
        }
    }

    pub fn set_disabled(&self, names: Vec<String>) {
        *self.disabled.write().expect("tool registry lock poisoned") = names;
    }

    pub fn is_disabled(&self, name: &str) -> bool {
        self.disabled
            .read()
            .expect("tool registry lock poisoned")
            .iter()
            .any(|disabled| disabled == name)
    }

    /// External tools the live configuration offers.
    pub fn enabled_external_tools(&self) -> Vec<Arc<dyn Tool>> {
        self.external_tools()
            .into_iter()
            .filter(|tool| !self.is_disabled(tool.name()))
            .collect()
    }

    /// Replaces the tools `source` provides.
    pub fn set_external(&self, source: &str, tools: Vec<Arc<dyn Tool>>) {
        self.external
            .write()
            .expect("tool registry lock poisoned")
            .insert(source.to_owned(), tools);
    }

    /// Drops the tools of every source not in `sources`.
    pub fn retain_external(&self, sources: &[&str]) {
        self.external
            .write()
            .expect("tool registry lock poisoned")
            .retain(|source, _| sources.contains(&source.as_str()));
    }

    pub fn external_tools(&self) -> Vec<Arc<dyn Tool>> {
        self.external
            .read()
            .expect("tool registry lock poisoned")
            .values()
            .flatten()
            .cloned()
            .collect()
    }

    pub fn register<T: Tool + 'static>(&self, tool: T) {
        self.insert(Arc::new(tool));
    }

    pub fn insert(&self, tool: Arc<dyn Tool>) {
        self.tools
            .write()
            .expect("tool registry lock poisoned")
            .insert(tool.name().to_owned(), tool);
    }

    /// A tool the live configuration offers.
    pub fn get(&self, name: &str) -> Option<Arc<dyn Tool>> {
        if self.is_disabled(name) {
            return None;
        }
        let builtin = self
            .tools
            .read()
            .expect("tool registry lock poisoned")
            .get(name)
            .cloned();
        builtin.or_else(|| {
            self.external_tools()
                .into_iter()
                .find(|tool| tool.name() == name)
        })
    }

    /// Every installed built-in and external tool.
    pub fn definitions(&self) -> Vec<ToolDefinition> {
        let builtin: Vec<Arc<dyn Tool>> = self
            .tools
            .read()
            .expect("tool registry lock poisoned")
            .values()
            .cloned()
            .collect();
        builtin
            .iter()
            .chain(&self.external_tools())
            .map(|tool| ToolDefinition {
                name: tool.name().to_owned(),
                description: tool.description().to_owned(),
                parameters: tool.parameters(),
            })
            .collect()
    }

    pub fn names(&self) -> Vec<String> {
        self.tools
            .read()
            .expect("tool registry lock poisoned")
            .keys()
            .cloned()
            .collect()
    }

    /// Every installed built-in tool.
    pub fn all_tools(&self) -> Vec<Arc<dyn Tool>> {
        self.tools
            .read()
            .expect("tool registry lock poisoned")
            .values()
            .cloned()
            .collect()
    }

    pub fn enabled_tools(&self) -> Vec<Arc<dyn Tool>> {
        self.all_tools()
            .into_iter()
            .filter(|tool| !self.is_disabled(tool.name()))
            .collect()
    }
}

impl Default for ToolRegistry {
    fn default() -> Self {
        Self::new()
    }
}

/// Per-engine session context: holds the tools available to a session.
///
/// For delegate agents, `scoped` creates a filtered view over the full pool.
/// The built-in tools Main runs with.
pub const MAIN_TOOLS: [&str; 13] = [
    "bash",
    "read",
    "write",
    "edit",
    "glob",
    "grep",
    "web_search",
    "web_fetch",
    "request_user_input",
    "skill_search",
    "skill_load",
    "delegate",
    "message",
];

/// The built-in tools a teammate, Project coordinator or specialist may hold under the basic
/// tool scope; everything else goes through the `rushdino` CLI from `bash`.
pub const TEAM_TOOLS: [&str; 10] = [
    "bash",
    "read",
    "write",
    "edit",
    "glob",
    "grep",
    "web_search",
    "web_fetch",
    "skill_search",
    "skill_load",
];

pub struct SessionToolContext {
    tools: Vec<Arc<dyn Tool>>,
    external: Option<Arc<ToolRegistry>>,
    discovery: Option<Arc<crate::tools::tool_search::ToolSearchTool>>,
    jev: Option<Arc<rushdino_common::jev::JevClient>>,
    tool_metrics: Option<Arc<crate::tool_call_metrics::ToolCallMetricsStore>>,
    tool_discovery: bool,
    /// Team agents get only [`TEAM_TOOLS`] and reach RushDino through the CLI (ADR 0045).
    basic_team: bool,
}

impl SessionToolContext {
    pub fn new(tools: Vec<Arc<dyn Tool>>) -> Self {
        Self {
            tools,
            external: None,
            discovery: None,
            jev: None,
            tool_metrics: None,
            tool_discovery: true,
            basic_team: false,
        }
    }

    /// A context that also offers the registry's current external tools.
    pub fn with_external(tools: Vec<Arc<dyn Tool>>, registry: Arc<ToolRegistry>) -> Self {
        Self {
            tools,
            external: Some(registry),
            discovery: None,
            jev: None,
            tool_metrics: None,
            tool_discovery: true,
            basic_team: false,
        }
    }

    /// Create a scoped context that only includes tools whose names are in `allowed`.
    /// If `allowed` is empty, all tools are included (unrestricted agent).
    pub fn scoped(pool: &[Arc<dyn Tool>], allowed: &[&str]) -> Self {
        let tools: Vec<Arc<dyn Tool>> = if allowed.is_empty() {
            pool.to_vec()
        } else {
            pool.iter()
                .filter(|t| allowed.contains(&t.name()))
                .cloned()
                .collect()
        };
        Self {
            tools,
            external: None,
            discovery: None,
            jev: None,
            tool_metrics: None,
            tool_discovery: true,
            basic_team: false,
        }
    }

    /// Whether the session finds tool schemas through `tool_search`.
    pub fn discovers_tools(&self) -> bool {
        self.tool_discovery
    }

    /// Main's simple harness: these built-in tools plus the operator's MCP tools, all sent every
    /// request. RushDino itself is driven through the `rushdino` CLI from `bash` (ADR 0045).
    pub fn for_main(&self) -> Self {
        Self {
            tools: self
                .tools
                .iter()
                .filter(|tool| MAIN_TOOLS.contains(&tool.name()))
                .cloned()
                .collect(),
            external: self.external.clone(),
            discovery: None,
            jev: None,
            tool_metrics: self.tool_metrics.clone(),
            tool_discovery: false,
            basic_team: self.basic_team,
        }
    }

    /// Creates a context with only the named built-in tools and no discovery,
    /// external tools, tool selection, or tool evaluation.
    pub fn restricted_to(&self, allowed: &[&str]) -> Self {
        Self {
            tools: self
                .tools
                .iter()
                .filter(|tool| allowed.contains(&tool.name()))
                .cloned()
                .collect(),
            external: None,
            discovery: None,
            jev: None,
            tool_metrics: None,
            tool_discovery: false,
            basic_team: false,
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
    ) -> Option<crate::tool_call_metrics::ToolCallObserver> {
        let execution = crate::tools::bash::current_tool_execution_context();
        let agent_id = trace
            .and_then(|trace| trace.attribution.agent_id.clone())
            .or_else(|| {
                execution
                    .as_ref()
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
                .or_else(|| execution.and_then(|context| context.conversation_id)),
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
        let mut tools: HashMap<_, _> = self
            .tools
            .iter()
            .map(|tool| {
                let source = self
                    .discovery
                    .as_ref()
                    .map(|search| search.selection_source(tool.name()))
                    .unwrap_or("unadvertised");
                (
                    tool.name().to_owned(),
                    (tool.description().to_owned(), source.to_owned()),
                )
            })
            .collect();
        if let Some(search) = &self.discovery {
            tools.insert(
                "tool_search".to_owned(),
                (search.description().to_owned(), "agent_search".to_owned()),
            );
        }
        tools
    }

    /// Limits team agents to [`TEAM_TOOLS`] (`agent.tool_scope = "basic"`).
    pub fn with_basic_team(mut self, basic: bool) -> Self {
        self.basic_team = basic;
        self
    }

    pub fn with_jev(mut self, jev: Option<Arc<rushdino_common::jev::JevClient>>) -> Self {
        self.jev = jev;
        self
    }

    pub async fn select_tools_for_turn(&self, query: &str) {
        if let (Some(jev), Some(discovery)) = (&self.jev, &self.discovery) {
            discovery.select_with_jev(jev, query).await;
        }
    }

    pub fn for_teammate(&self, allowed: &[&str]) -> Self {
        self.for_agent(allowed, false, false)
    }

    pub fn for_project_pm(&self, allowed: &[&str]) -> Self {
        self.for_agent(allowed, true, true)
    }

    /// Main's Project coordinator uses ordinary tools plus delegation, while
    /// project scope removes global management and cross-conversation tools.
    pub fn for_project_main(&self) -> Self {
        self.for_agent(&[], true, true)
    }

    pub fn for_project_specialist(&self, allowed: &[&str]) -> Self {
        let mut allowed = allowed
            .iter()
            .copied()
            .filter(|name| *name != "delegate")
            .collect::<Vec<_>>();
        if allowed.is_empty() {
            // An empty allowlist means unrestricted for ordinary teammates.
            allowed.push("__project_specialist_no_tools__");
        }
        self.for_agent(&allowed, false, true)
    }

    fn for_agent(&self, allowed: &[&str], pm: bool, project: bool) -> Self {
        if self.basic_team {
            return self.for_basic_agent(allowed, pm, project);
        }
        let mut pool = self.tools.clone();
        if let Some(external) = &self.external {
            pool.extend(external.enabled_external_tools());
        }
        pool.retain(|tool| {
            let name = tool.name();
            (!crate::tools::agent_team::MAIN_ONLY_TOOLS.contains(&name)
                || (pm && name == "agent_team"))
                && (!project
                    || !crate::tools::agent_team::PROJECT_TEAM_BLOCKED_TOOLS.contains(&name))
                && (!project || pm || !matches!(name, "workflow" | "task"))
        });
        let mut allowed_with_skill_tools = allowed.to_vec();
        if !allowed.is_empty() && allowed.contains(&"read") {
            allowed_with_skill_tools.extend(["skill_search", "skill_load"]);
        }
        let mut scoped = Self::scoped(&pool, &allowed_with_skill_tools).with_jev(self.jev.clone());
        scoped.tool_metrics = self.tool_metrics.clone();
        scoped
    }

    /// A team agent's basic harness: the [`TEAM_TOOLS`] it was given, always with `bash` for the
    /// CLI, `read` and the skill tools. A coordinator, or a teammate outside a Project that was
    /// given it, also delegates. An operator's MCP tool stays only when named. Every schema is
    /// sent each request. A placeholder-only allowlist still means no tools.
    fn for_basic_agent(&self, allowed: &[&str], pm: bool, project: bool) -> Self {
        let no_tools = !allowed.is_empty() && allowed.iter().all(|name| name.starts_with("__"));
        let unrestricted = allowed.is_empty();
        let keep = |name: &str| {
            !no_tools
                && (matches!(name, "bash" | "read" | "skill_search" | "skill_load")
                    || (TEAM_TOOLS.contains(&name) && (unrestricted || allowed.contains(&name)))
                    || (name == "delegate" && (pm || (!project && allowed.contains(&name)))))
        };
        let mut tools: Vec<Arc<dyn Tool>> = self
            .tools
            .iter()
            .filter(|tool| keep(tool.name()))
            .cloned()
            .collect();
        if let Some(external) = &self.external {
            tools.extend(
                external
                    .enabled_external_tools()
                    .into_iter()
                    .filter(|tool| !no_tools && allowed.contains(&tool.name())),
            );
        }
        Self {
            tools,
            external: None,
            discovery: None,
            jev: None,
            tool_metrics: self.tool_metrics.clone(),
            tool_discovery: false,
            basic_team: true,
        }
    }

    pub fn for_turn(&self, registry: &ToolRegistry) -> (ToolRegistry, Self) {
        let mut scoped = ToolRegistry::new();
        scoped.disabled = registry.disabled.clone();
        let external = self
            .external
            .as_ref()
            .map(|registry| registry.enabled_external_tools())
            .unwrap_or_default();
        for tool in self.tools.iter().chain(&external) {
            if !registry.is_disabled(tool.name())
                && tool.name() != "tool_search"
                && scoped.get(tool.name()).is_none()
            {
                scoped.insert(tool.clone());
            }
        }
        let tools = scoped.all_tools();
        if !self.tool_discovery {
            return (
                scoped,
                Self {
                    tools,
                    external: None,
                    discovery: None,
                    jev: None,
                    tool_metrics: None,
                    tool_discovery: false,
                    basic_team: false,
                },
            );
        }
        let search = Arc::new(crate::tools::tool_search::ToolSearchTool::new(
            scoped.definitions(),
            registry.disabled.clone(),
        ));
        scoped.insert(search.clone());
        (
            scoped,
            Self {
                tools,
                external: None,
                discovery: Some(search),
                jev: self.jev.clone(),
                tool_metrics: self.tool_metrics.clone(),
                tool_discovery: true,
                basic_team: false,
            },
        )
    }

    /// Returns the tools available in this context.
    pub fn pool_tools(&self) -> &[Arc<dyn Tool>] {
        &self.tools
    }

    /// Definitions exposed to the model, sorted by name.
    pub fn active_definitions(&self) -> Vec<ToolDefinition> {
        if let Some(search) = &self.discovery {
            return search.active_definitions();
        }
        let external = self
            .external
            .as_ref()
            .map(|registry| registry.enabled_external_tools())
            .unwrap_or_default();
        let mut defs: Vec<ToolDefinition> = self
            .tools
            .iter()
            .chain(&external)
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
mod session_ctx_tests {
    use super::*;
    use async_trait::async_trait;
    use serde_json::{json, Value};

    struct FakeTool {
        n: &'static str,
    }
    #[async_trait]
    impl Tool for FakeTool {
        fn name(&self) -> &str {
            self.n
        }
        fn description(&self) -> &str {
            "fake"
        }
        fn parameters(&self) -> Value {
            json!({})
        }
        async fn execute(&self, _: Value) -> rushdino_common::Result<String> {
            Ok(String::new())
        }
    }

    #[test]
    fn main_gets_the_basic_tools_without_discovery() {
        let pool: Vec<Arc<dyn Tool>> = ["bash", "read", "task", "workflow", "project", "delegate"]
            .into_iter()
            .map(|n| Arc::new(FakeTool { n }) as Arc<dyn Tool>)
            .collect();
        let main = SessionToolContext::new(pool).for_main();
        let names: Vec<String> = main
            .active_definitions()
            .into_iter()
            .map(|d| d.name)
            .collect();
        assert_eq!(names, ["bash", "delegate", "read"]);
        assert!(!main.discovers_tools());
        let (registry, _) = main.for_turn(&ToolRegistry::new());
        assert!(registry.get("tool_search").is_none());
    }

    fn make_pool() -> Vec<Arc<dyn Tool>> {
        vec![
            Arc::new(FakeTool { n: "read" }),
            Arc::new(FakeTool { n: "cron_create" }),
            Arc::new(FakeTool { n: "web_search" }),
        ]
    }

    #[test]
    fn active_definitions_sorted_by_name() {
        let ctx = SessionToolContext::new(make_pool());
        let defs = ctx.active_definitions();
        let names: Vec<&str> = defs.iter().map(|d| d.name.as_str()).collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted);
    }
}

#[cfg(test)]
#[path = "tool_registry_skill_tests.rs"]
mod skill_tests;
