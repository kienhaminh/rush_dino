use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};
use tempfile::tempdir;

use crate::tool_registry::{SessionToolContext, Tool, ToolRegistry};

struct FakeTool(&'static str);

#[async_trait]
impl Tool for FakeTool {
    fn name(&self) -> &str {
        self.0
    }

    fn description(&self) -> &str {
        "fake capability"
    }

    fn parameters(&self) -> Value {
        json!({"type":"object","properties":{}})
    }

    async fn execute(&self, _: Value) -> rushdino_common::Result<String> {
        Ok(String::new())
    }
}

#[tokio::test]
async fn skill_tools_follow_read_scope_and_are_discoverable_through_tool_search() {
    let home = tempdir().unwrap();
    let skills = Arc::new(crate::skill_manager::SkillManager::new(
        home.path().join("skills"),
    ));
    let pool: Vec<Arc<dyn Tool>> = vec![
        Arc::new(FakeTool("read")),
        Arc::new(FakeTool("glob")),
        Arc::new(crate::tools::skill_search::SkillSearchTool::new(
            skills.clone(),
        )),
        Arc::new(crate::tools::skill_load::SkillLoadTool::new(skills)),
    ];
    let context = SessionToolContext::new(pool);
    let registry = ToolRegistry::new();

    let (_, read_turn) = context.for_teammate(&["read"]).for_turn(&registry);
    let names: Vec<_> = read_turn
        .active_definitions()
        .into_iter()
        .map(|definition| definition.name)
        .collect();
    assert!(names.iter().any(|name| name == "skill_search"));
    assert!(names.iter().any(|name| name == "tool_search"));
    assert!(!names.iter().any(|name| name == "skill_load"));

    read_turn
        .discovery
        .as_ref()
        .unwrap()
        .execute(json!({"query":"skill_load"}))
        .await
        .unwrap();
    assert!(read_turn
        .active_definitions()
        .iter()
        .any(|definition| definition.name == "skill_load"));

    let (_, restricted_turn) = context.for_teammate(&["glob"]).for_turn(&registry);
    assert!(!restricted_turn
        .pool_tools()
        .iter()
        .any(|tool| tool.name() == "skill_search" || tool.name() == "skill_load"));
}
