use super::*;
use async_trait::async_trait;
use serde_json::{json, Value};

struct FakeTool {
    n: &'static str,
    availability: ToolAvailability,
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
    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(self.n, ToolCategory::Registered, self.availability)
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
fn main_gets_only_the_basic_tools() {
    let pool: Vec<Arc<dyn Tool>> = [
        ("bash", ToolAvailability::BaseBot),
        ("read", ToolAvailability::BaseBot),
        ("task", ToolAvailability::Contextual),
        ("message_agent", ToolAvailability::BaseBot),
    ]
    .into_iter()
    .map(|(n, availability)| Arc::new(FakeTool { n, availability }) as Arc<dyn Tool>)
    .collect();
    let main = SessionToolContext::new(pool).for_main();
    let names: Vec<String> = main
        .active_definitions()
        .into_iter()
        .map(|d| d.name)
        .collect();
    assert_eq!(names, ["bash", "message_agent", "read"]);
}

#[test]
fn tool_sources_reports_core_and_live_external_sources_without_unadvertised() {
    let pool: Vec<Arc<dyn Tool>> = vec![Arc::new(FakeTool {
        n: "bash",
        availability: ToolAvailability::BaseBot,
    })];
    let external_registry = Arc::new(ToolRegistry::new());
    let ctx = SessionToolContext::with_external(pool, external_registry.clone()).for_main();

    let initial = ctx.tool_sources();
    assert_eq!(initial.get("bash").map(|(_, s)| s.as_str()), Some("core"));
    assert!(!initial.contains_key("space_tool"));

    struct SpaceTool;
    #[async_trait]
    impl Tool for SpaceTool {
        fn name(&self) -> &str {
            "space_tool"
        }
        fn description(&self) -> &str {
            "space"
        }
        fn parameters(&self) -> Value {
            json!({})
        }
        fn metadata(&self) -> ToolMetadata {
            ToolMetadata::space("notes", "space_tool")
        }
        async fn execute_with_context(
            &self,
            _: &crate::tool_contract::ToolContext,
            _: Value,
        ) -> rushdino_common::Result<String> {
            Ok(String::new())
        }
    }
    external_registry.register(SpaceTool);

    let refreshed = ctx.tool_sources();
    assert_eq!(
        refreshed.get("space_tool").map(|(_, s)| s.as_str()),
        Some("external")
    );
    assert_eq!(
        refreshed.get("bash").map(|(_, s)| s.as_str()),
        Some("core")
    );
}
