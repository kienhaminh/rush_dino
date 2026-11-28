use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};

use crate::tool_registry::{SessionToolContext, Tool, ToolRegistry, SPACE_SOURCE_PREFIX};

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
        "message_agent",
        "agent_inbox",
        "fixture_tool",
    ]
    .into_iter()
    .map(|name| Arc::new(FakeTool(name)) as Arc<dyn Tool>)
    .collect();
    let context = SessionToolContext::new(pool);

    let teammate = context.for_teammate(&["write", "glob", "agent_inbox", "fixture_tool"]);
    assert_eq!(
        names(&teammate),
        [
            "bash",
            "glob",
            "message_agent",
            "read",
            "skill_load",
            "skill_search",
            "write"
        ]
    );

    let unrestricted = context.for_teammate(&[]);
    assert!(names(&unrestricted).contains(&"message_agent".to_owned()));
    assert!(names(&unrestricted).contains(&"web_fetch".to_owned()));

    let messaging = context.for_teammate(&["read", "message_agent"]);
    assert!(names(&messaging).contains(&"message_agent".to_owned()));
    assert!(names(&messaging).contains(&"bash".to_owned()));

    let none = context.for_teammate(&["__no_tools__"]);
    assert!(names(&none).is_empty());
}

#[test]
fn enabled_space_tools_filters_by_prefix_and_disabled_list() {
    let registry = ToolRegistry::new();
    registry.set_external(
        &format!("{SPACE_SOURCE_PREFIX}build"),
        vec![Arc::new(FakeTool("build_space"))],
    );
    registry.set_external(
        &format!("{SPACE_SOURCE_PREFIX}research"),
        vec![Arc::new(FakeTool("research_space"))],
    );
    registry.set_external("mcp:github", vec![Arc::new(FakeTool("github_issue"))]);

    let mut space_names: Vec<String> = registry
        .enabled_space_tools()
        .into_iter()
        .map(|tool| tool.name().to_owned())
        .collect();
    space_names.sort();
    assert_eq!(space_names, ["build_space", "research_space"]);

    registry.set_disabled(vec!["research_space".to_owned()]);
    let space_names: Vec<String> = registry
        .enabled_space_tools()
        .into_iter()
        .map(|tool| tool.name().to_owned())
        .collect();
    assert_eq!(space_names, ["build_space"]);

    registry.remove_external(&format!("{SPACE_SOURCE_PREFIX}build"));
    assert!(registry.enabled_space_tools().is_empty());
}

#[test]
fn main_and_teammates_receive_enabled_space_tools_unless_no_tools() {
    let registry = Arc::new(ToolRegistry::new());
    for name in ["bash", "read", "message", "send_user", "list_spaces", "capabilities"] {
        registry.register(FakeTool(name));
    }
    registry.set_external(
        &format!("{SPACE_SOURCE_PREFIX}build"),
        vec![Arc::new(FakeTool("build_space"))],
    );
    registry.set_external(
        &format!("{SPACE_SOURCE_PREFIX}office"),
        vec![Arc::new(FakeTool("office_space"))],
    );
    registry.set_external("mcp:github", vec![Arc::new(FakeTool("github_issue"))]);
    registry.set_disabled(vec!["office_space".to_owned()]);

    let ctx = SessionToolContext::with_external(registry.enabled_tools(), registry.clone());

    let main_chat_names = names(&ctx.for_main_chat());
    assert!(main_chat_names.contains(&"list_spaces".to_owned()));
    assert!(main_chat_names.contains(&"build_space".to_owned()));
    assert!(main_chat_names.contains(&"github_issue".to_owned()));
    assert!(!main_chat_names.contains(&"office_space".to_owned()));
    assert!(!main_chat_names.contains(&"message".to_owned()));

    let teammate_names = names(&ctx.for_teammate(&["read", "message_agent"]));
    assert!(teammate_names.contains(&"list_spaces".to_owned()));
    assert!(teammate_names.contains(&"build_space".to_owned()));
    assert!(!teammate_names.contains(&"office_space".to_owned()));
    assert!(!teammate_names.contains(&"github_issue".to_owned()));

    let teammate_with_mcp = names(&ctx.for_teammate(&["read", "github_issue", "build_space"]));
    assert_eq!(
        teammate_with_mcp
            .iter()
            .filter(|name| name.as_str() == "build_space")
            .count(),
        1
    );
    assert!(teammate_with_mcp.contains(&"github_issue".to_owned()));

    let unrestricted_names = names(&ctx.for_teammate(&[]));
    assert!(unrestricted_names.contains(&"build_space".to_owned()));
    assert!(unrestricted_names.contains(&"list_spaces".to_owned()));
    assert!(!unrestricted_names.contains(&"office_space".to_owned()));

    let no_tools = names(&ctx.for_teammate(&["__no_tools__"]));
    assert!(no_tools.is_empty());
}
