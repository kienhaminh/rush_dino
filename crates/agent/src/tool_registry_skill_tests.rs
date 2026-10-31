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

fn names(context: &SessionToolContext) -> Vec<String> {
    let mut names: Vec<_> = context
        .active_definitions()
        .into_iter()
        .map(|definition| definition.name)
        .collect();
    names.sort();
    names
}

#[test]
fn basic_team_agents_get_only_basic_tools_and_bash_for_the_cli() {
    let pool: Vec<Arc<dyn Tool>> = [
        "bash",
        "read",
        "write",
        "edit",
        "glob",
        "grep",
        "web_fetch",
        "skill_search",
        "skill_load",
        "delegate",
        "agent_inbox",
        "library_search",
        "workflow",
        "ask_main",
    ]
    .into_iter()
    .map(|name| Arc::new(FakeTool(name)) as Arc<dyn Tool>)
    .collect();
    let context = SessionToolContext::new(pool).with_basic_team(true);

    let teammate = context.for_teammate(&["write", "glob", "agent_inbox", "library_search"]);
    assert_eq!(
        names(&teammate),
        [
            "bash",
            "glob",
            "read",
            "skill_load",
            "skill_search",
            "write"
        ]
    );
    assert!(!teammate.discovers_tools());

    let unrestricted = context.for_teammate(&[]);
    assert!(!names(&unrestricted).contains(&"workflow".to_owned()));
    assert!(!names(&unrestricted).contains(&"delegate".to_owned()));
    assert!(names(&unrestricted).contains(&"web_fetch".to_owned()));

    let coordinator = context.for_project_main();
    assert!(names(&coordinator).contains(&"delegate".to_owned()));
    assert!(!names(&coordinator).contains(&"workflow".to_owned()));

    let specialist = context.for_project_specialist(&["read", "delegate"]);
    assert!(!names(&specialist).contains(&"delegate".to_owned()));
    assert!(names(&specialist).contains(&"bash".to_owned()));

    let none = context.for_teammate(&["__workflow_session_no_tools__"]);
    assert!(names(&none).is_empty());

    let full = SessionToolContext::new(
        ["agent_inbox", "read"]
            .into_iter()
            .map(|name| Arc::new(FakeTool(name)) as Arc<dyn Tool>)
            .collect(),
    );
    assert!(names(&full.for_teammate(&["agent_inbox"])).contains(&"agent_inbox".to_owned()));
}
