use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};

use crate::tool_registry::{SessionToolContext, Tool};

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
fn team_agents_get_only_basic_tools_and_bash_for_the_cli() {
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
    let context = SessionToolContext::new(pool);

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
}
