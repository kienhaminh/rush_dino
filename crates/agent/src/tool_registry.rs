use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, RwLock},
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
    async fn execute(&self, args: Value) -> Result<String>;
}

pub struct ToolRegistry {
    tools: RwLock<HashMap<String, Arc<dyn Tool>>>,
    /// Tools discovered at runtime (MCP servers), keyed by source.
    external: RwLock<BTreeMap<String, Vec<Arc<dyn Tool>>>>,
    /// Installed tools the live configuration leaves out.
    disabled: RwLock<Vec<String>>,
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self {
            tools: RwLock::new(HashMap::new()),
            external: RwLock::new(BTreeMap::new()),
            disabled: RwLock::new(Vec::new()),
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
pub struct SessionToolContext {
    tools: Vec<Arc<dyn Tool>>,
    external: Option<Arc<ToolRegistry>>,
}

impl SessionToolContext {
    pub fn new(tools: Vec<Arc<dyn Tool>>) -> Self {
        Self {
            tools,
            external: None,
        }
    }

    /// A context that also offers the registry's current external tools.
    pub fn with_external(tools: Vec<Arc<dyn Tool>>, registry: Arc<ToolRegistry>) -> Self {
        Self {
            tools,
            external: Some(registry),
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
        }
    }

    /// Returns the tools available in this context.
    pub fn pool_tools(&self) -> &[Arc<dyn Tool>] {
        &self.tools
    }

    /// Definitions for all tools, sorted by name.
    pub fn active_definitions(&self) -> Vec<ToolDefinition> {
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
    use std::sync::atomic::{AtomicUsize, Ordering};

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

    fn make_pool() -> Vec<Arc<dyn Tool>> {
        vec![
            Arc::new(FakeTool { n: "read" }),
            Arc::new(FakeTool { n: "cron_create" }),
            Arc::new(FakeTool { n: "web_search" }),
        ]
    }

    struct SentinelTool(Arc<AtomicUsize>);

    #[async_trait]
    impl Tool for SentinelTool {
        fn name(&self) -> &str {
            "sentinel"
        }

        fn description(&self) -> &str {
            "increments a counter when executed"
        }

        fn parameters(&self) -> Value {
            json!({"type": "object", "properties": {}})
        }

        async fn execute(&self, _: Value) -> Result<String> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok("executed".to_owned())
        }
    }

    #[tokio::test]
    async fn normal_registry_preserves_tool_execution() {
        let registry = ToolRegistry::new();
        let executions = Arc::new(AtomicUsize::new(0));
        registry.register(SentinelTool(executions.clone()));

        let result = registry
            .get("sentinel")
            .expect("registered tool")
            .execute(json!({}))
            .await
            .expect("normal execution should work");

        assert_eq!(result, "executed");
        assert_eq!(executions.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn new_includes_all_tools() {
        let ctx = SessionToolContext::new(make_pool());
        assert_eq!(ctx.active_definitions().len(), 3);
    }

    #[test]
    fn scoped_filters_pool() {
        let pool = make_pool();
        let ctx = SessionToolContext::scoped(&pool, &["read", "web_search"]);
        let names: Vec<String> = ctx
            .pool_tools()
            .iter()
            .map(|t| t.name().to_owned())
            .collect();
        assert_eq!(names.len(), 2);
        assert!(names.contains(&"read".to_owned()));
        assert!(names.contains(&"web_search".to_owned()));
        assert!(!names.contains(&"cron_create".to_owned()));
    }

    #[test]
    fn scoped_empty_allows_all() {
        let pool = make_pool();
        let ctx = SessionToolContext::scoped(&pool, &[]);
        assert_eq!(ctx.pool_tools().len(), 3);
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
