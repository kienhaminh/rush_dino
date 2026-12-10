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
    async fn execute_with_context(
        &self,
        _: &crate::tool_contract::ToolContext,
        _: Value,
    ) -> rushdino_common::Result<String> {
        Ok(String::new())
    }
}

struct GuidedTool {
    n: &'static str,
    guide: Option<&'static str>,
}

#[async_trait]
impl Tool for GuidedTool {
    fn name(&self) -> &str {
        self.n
    }
    fn description(&self) -> &str {
        "guided"
    }
    fn parameters(&self) -> Value {
        json!({})
    }
    fn prompt_guide(&self) -> Option<&str> {
        self.guide
    }
    async fn execute_with_context(
        &self,
        _: &crate::tool_contract::ToolContext,
        _: Value,
    ) -> rushdino_common::Result<String> {
        Ok(String::new())
    }
}

#[test]
fn each_tool_brings_its_own_prompt_guide_in_name_order() {
    let tools: Vec<Arc<dyn Tool>> = vec![
        Arc::new(GuidedTool {
            n: "write",
            guide: Some("Write guide."),
        }),
        Arc::new(GuidedTool {
            n: "read",
            guide: None,
        }),
        Arc::new(GuidedTool {
            n: "bash",
            guide: Some("Bash guide."),
        }),
        Arc::new(GuidedTool {
            n: "bash",
            guide: Some("Shadowed bash guide."),
        }),
    ];
    let ctx = SessionToolContext::new(tools);
    assert_eq!(ctx.active_prompt_guides(), ["Bash guide.", "Write guide."]);
    assert_eq!(
        ctx.restricted_to(&["read", "write"]).active_prompt_guides(),
        ["Write guide."]
    );
}

#[test]
fn workspace_offers_all_registered_core_tools() {
    let pool: Vec<Arc<dyn Tool>> = ["bash", "read", "task", "message_agent"]
        .into_iter()
        .map(|n| Arc::new(FakeTool { n }) as Arc<dyn Tool>)
        .collect();
    let main = SessionToolContext::new(pool).workspace();
    let names: Vec<String> = main
        .active_definitions()
        .into_iter()
        .map(|d| d.name)
        .collect();
    assert_eq!(names, ["bash", "message_agent", "read", "task"]);
}

#[test]
fn tool_sources_reports_core_and_live_external_sources_without_unadvertised() {
    let pool: Vec<Arc<dyn Tool>> = vec![Arc::new(FakeTool { n: "bash" })];
    let external_registry = Arc::new(ToolRegistry::new());
    external_registry.insert(pool[0].clone());
    let ctx = SessionToolContext::with_external(pool, external_registry.clone()).workspace();

    let initial = ctx.tool_sources();
    assert_eq!(initial.get("bash").map(|(_, s)| s.as_str()), Some("core"));
    assert!(!initial.contains_key("mcp_tool"));

    struct McpTool;
    #[async_trait]
    impl Tool for McpTool {
        fn name(&self) -> &str {
            "mcp_tool"
        }
        fn description(&self) -> &str {
            "mcp"
        }
        fn parameters(&self) -> Value {
            json!({})
        }
        fn metadata(&self) -> ToolMetadata {
            ToolMetadata::mcp("notes", "mcp_tool")
        }
        async fn execute_with_context(
            &self,
            _: &crate::tool_contract::ToolContext,
            _: Value,
        ) -> rushdino_common::Result<String> {
            Ok(String::new())
        }
    }
    external_registry.register(McpTool);

    let refreshed = ctx.tool_sources();
    assert_eq!(
        refreshed.get("mcp_tool").map(|(_, s)| s.as_str()),
        Some("external")
    );
    assert_eq!(refreshed.get("bash").map(|(_, s)| s.as_str()), Some("core"));
}
