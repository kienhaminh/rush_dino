use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
};

use async_trait::async_trait;
use serde_json::Value;

use rushdino_common::Result;
use rushdino_providers::types::ToolDefinition;

use crate::ensure_legacy_execution_allowed;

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
    /// Whether this concrete tool is safe to expose while the legacy execution
    /// surface is fenced by the orchestration pilot.
    fn available_during_pilot(&self) -> bool {
        false
    }
    async fn execute(&self, args: Value) -> Result<String>;
}

pub struct ToolRegistry {
    tools: RwLock<HashMap<String, Arc<dyn Tool>>>,
    legacy_execution_blocked: bool,
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self::new_with_legacy_execution_blocked(false)
    }

    /// Construct a registry whose execution policy is fixed for its lifetime.
    pub fn new_with_legacy_execution_blocked(legacy_execution_blocked: bool) -> Self {
        Self {
            tools: RwLock::new(HashMap::new()),
            legacy_execution_blocked,
        }
    }

    pub fn register<T: Tool + 'static>(&self, tool: T) {
        let tool: Arc<dyn Tool> = Arc::new(tool);
        let tool = if self.legacy_execution_blocked && !tool.available_during_pilot() {
            Arc::new(ExecutionBlockedTool { inner: tool }) as Arc<dyn Tool>
        } else {
            tool
        };
        self.tools
            .write()
            .expect("tool registry lock poisoned")
            .insert(tool.name().to_owned(), tool);
    }

    pub fn get(&self, name: &str) -> Option<Arc<dyn Tool>> {
        self.tools
            .read()
            .expect("tool registry lock poisoned")
            .get(name)
            .cloned()
    }

    pub fn definitions(&self) -> Vec<ToolDefinition> {
        self.tools
            .read()
            .expect("tool registry lock poisoned")
            .values()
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

    pub fn all_tools(&self) -> Vec<Arc<dyn Tool>> {
        self.tools
            .read()
            .expect("tool registry lock poisoned")
            .values()
            .cloned()
            .collect()
    }
}

impl Default for ToolRegistry {
    fn default() -> Self {
        Self::new()
    }
}

/// Keeps the public tool shape while fencing execution, including tools registered later.
struct ExecutionBlockedTool {
    inner: Arc<dyn Tool>,
}

#[async_trait]
impl Tool for ExecutionBlockedTool {
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn description(&self) -> &str {
        self.inner.description()
    }

    fn parameters(&self) -> Value {
        self.inner.parameters()
    }

    fn max_calls_per_turn(&self) -> Option<usize> {
        self.inner.max_calls_per_turn()
    }

    async fn execute(&self, args: Value) -> Result<String> {
        match ensure_legacy_execution_allowed(true) {
            Err(error) => Err(error),
            Ok(()) => self.inner.execute(args).await,
        }
    }
}

/// Per-engine session context: holds the tools available to a session.
///
/// For delegate agents, `scoped` creates a filtered view over the full pool.
pub struct SessionToolContext {
    tools: Vec<Arc<dyn Tool>>,
}

impl SessionToolContext {
    pub fn new(tools: Vec<Arc<dyn Tool>>) -> Self {
        Self { tools }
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
        Self { tools }
    }

    /// Returns the tools available in this context.
    pub fn pool_tools(&self) -> &[Arc<dyn Tool>] {
        &self.tools
    }

    /// Definitions for all tools, sorted by name.
    pub fn active_definitions(&self) -> Vec<ToolDefinition> {
        let mut defs: Vec<ToolDefinition> = self
            .tools
            .iter()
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

    struct PilotSafeTool(&'static str);

    #[async_trait]
    impl Tool for PilotSafeTool {
        fn name(&self) -> &str {
            self.0
        }

        fn description(&self) -> &str {
            "pilot-safe test tool"
        }

        fn parameters(&self) -> Value {
            json!({"type": "object", "properties": {}})
        }

        fn available_during_pilot(&self) -> bool {
            true
        }

        async fn execute(&self, _: Value) -> Result<String> {
            Ok("executed".to_owned())
        }
    }

    #[tokio::test]
    async fn blocked_registry_wraps_late_tools_in_every_access_path() {
        let registry = ToolRegistry::new_with_legacy_execution_blocked(true);
        let executions = Arc::new(AtomicUsize::new(0));

        // This models MCP/tools registered after engine construction.
        registry.register(SentinelTool(executions.clone()));
        let from_get = registry.get("sentinel").expect("registered tool");
        let from_all_tools = registry.all_tools().pop().expect("tool pool");
        let session = SessionToolContext::new(registry.all_tools());

        for tool in [from_get, from_all_tools, session.pool_tools()[0].clone()] {
            let error = tool
                .execute(json!({}))
                .await
                .expect_err("pilot should block registered tools");
            assert!(matches!(
                error,
                rushdino_common::AppError::PilotSetup {
                    code: "unsupported_in_pilot",
                    ..
                }
            ));
        }
        assert_eq!(executions.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn blocked_registry_keeps_work_and_history_available() {
        let registry = ToolRegistry::new_with_legacy_execution_blocked(true);
        registry.register(PilotSafeTool("work"));
        registry.register(PilotSafeTool("conversation_history"));

        for name in ["work", "conversation_history"] {
            let result = registry
                .get(name)
                .expect("pilot-safe tool is registered")
                .execute(json!({}))
                .await;
            assert!(result.is_ok(), "{name} should remain available in pilot");
        }
    }

    #[tokio::test]
    async fn blocked_registry_does_not_allow_tools_to_impersonate_safe_names() {
        let registry = ToolRegistry::new_with_legacy_execution_blocked(true);
        registry.register(FakeTool { n: "work" });

        let error = registry
            .get("work")
            .expect("registered tool")
            .execute(json!({}))
            .await
            .expect_err("a tool name alone does not grant pilot access");
        assert!(matches!(
            error,
            rushdino_common::AppError::PilotSetup {
                code: "unsupported_in_pilot",
                ..
            }
        ));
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
