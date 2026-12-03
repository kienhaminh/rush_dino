use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};

use crate::tool_registry::{
    SessionToolContext, Tool, ToolAvailability, ToolCategory, ToolMetadata, ToolRegistry,
    ToolSource,
};

struct FakeTool {
    name: &'static str,
    availability: ToolAvailability,
    source: ToolSource,
}

impl FakeTool {
    fn base(name: &'static str) -> Arc<dyn Tool> {
        Arc::new(Self {
            name,
            availability: ToolAvailability::BaseBot,
            source: ToolSource::BuiltIn,
        })
    }

    fn workspace(name: &'static str) -> Arc<dyn Tool> {
        Arc::new(Self {
            name,
            availability: ToolAvailability::FullWorkspace,
            source: ToolSource::BuiltIn,
        })
    }

    fn core(name: &'static str) -> Arc<dyn Tool> {
        Arc::new(Self {
            name,
            availability: ToolAvailability::BaseBot,
            source: ToolSource::ServerCore,
        })
    }

    fn space(space_id: &str, name: &'static str) -> Arc<dyn Tool> {
        Arc::new(Self {
            name,
            availability: ToolAvailability::Contextual,
            source: ToolSource::Space(space_id.to_owned()),
        })
    }

    fn mcp(server: &str, name: &'static str) -> Arc<dyn Tool> {
        Arc::new(Self {
            name,
            availability: ToolAvailability::Contextual,
            source: ToolSource::Mcp(server.to_owned()),
        })
    }

    fn unlisted(name: &'static str) -> Arc<dyn Tool> {
        Arc::new(Self {
            name,
            availability: ToolAvailability::Contextual,
            source: ToolSource::BuiltIn,
        })
    }
}

#[async_trait]
impl Tool for FakeTool {
    fn name(&self) -> &str {
        self.name
    }

    fn description(&self) -> &str {
        "fake capability"
    }

    fn parameters(&self) -> Value {
        json!({"type":"object","properties":{}})
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata {
            name: self.name.into(),
            category: ToolCategory::Registered,
            availability: self.availability,
            source: self.source.clone(),
            max_calls_per_turn: None,
            concurrency_safe: false,
            timeout: None,
        }
    }

    async fn execute_with_context(&self, _: &crate::ToolContext, _: Value) -> rushdino_common::Result<String> {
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
    let pool: Vec<Arc<dyn Tool>> = vec![
        FakeTool::base("bash"),
        FakeTool::base("read"),
        FakeTool::workspace("write"),
        FakeTool::workspace("edit"),
        FakeTool::workspace("glob"),
        FakeTool::workspace("grep"),
        FakeTool::workspace("web_fetch"),
        FakeTool::base("skill_search"),
        FakeTool::base("skill_load"),
        FakeTool::base("message_agent"),
        FakeTool::unlisted("agent_inbox"),
        FakeTool::unlisted("fixture_tool"),
    ];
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
fn enabled_space_tools_filters_by_source_and_disabled_list() {
    let registry = ToolRegistry::new();
    registry.replace_source(
        ToolSource::Space("build".into()),
        vec![FakeTool::space("build", "build_space")],
    );
    registry.replace_source(
        ToolSource::Space("research".into()),
        vec![FakeTool::space("research", "research_space")],
    );
    registry.replace_source(
        ToolSource::Mcp("github".into()),
        vec![FakeTool::mcp("github", "github_issue")],
    );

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

    registry.remove_source(&ToolSource::Space("build".into()));
    assert!(registry.enabled_space_tools().is_empty());
}

#[test]
fn main_and_teammates_receive_enabled_space_tools_unless_no_tools() {
    let registry = Arc::new(ToolRegistry::new());
    for tool in [
        FakeTool::base("bash"),
        FakeTool::base("read"),
        FakeTool::workspace("write"),
        FakeTool::workspace("edit"),
        FakeTool::workspace("glob"),
        FakeTool::workspace("grep"),
        FakeTool::workspace("web_search"),
        FakeTool::workspace("web_fetch"),
        FakeTool::base("request_user_input"),
        FakeTool::base("channel_send"),
        FakeTool::unlisted("message"),
        FakeTool::base("send_user"),
        FakeTool::core("list_spaces"),
        FakeTool::core("capabilities"),
    ] {
        registry.insert(tool);
    }
    registry.replace_source(
        ToolSource::Space("build".into()),
        vec![FakeTool::space("build", "build_space")],
    );
    registry.replace_source(
        ToolSource::Space("office".into()),
        vec![FakeTool::space("office", "office_space")],
    );
    registry.replace_source(
        ToolSource::Mcp("github".into()),
        vec![FakeTool::mcp("github", "github_issue")],
    );
    registry.set_disabled(vec!["office_space".to_owned()]);

    let ctx = SessionToolContext::with_external(registry.enabled_tools(), registry.clone());

    let main_names = names(&ctx.for_main());
    assert!(main_names.contains(&"list_spaces".to_owned()));
    assert!(main_names.contains(&"build_space".to_owned()));
    assert!(main_names.contains(&"github_issue".to_owned()));
    assert!(main_names.contains(&"send_user".to_owned()));
    assert!(!main_names.contains(&"office_space".to_owned()));
    assert!(!main_names.contains(&"message".to_owned()));

    let teammate_names = names(&ctx.for_teammate(&["read", "message_agent"]));
    assert!(teammate_names.contains(&"list_spaces".to_owned()));
    assert!(teammate_names.contains(&"build_space".to_owned()));
    assert!(teammate_names.contains(&"request_user_input".to_owned()));
    assert!(teammate_names.contains(&"send_user".to_owned()));
    assert!(teammate_names.contains(&"channel_send".to_owned()));
    assert!(!teammate_names.contains(&"office_space".to_owned()));
    assert!(!teammate_names.contains(&"github_issue".to_owned()));
    assert!(!teammate_names.contains(&"write".to_owned()));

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
    assert_eq!(unrestricted_names, main_names);
    for expected in [
        "bash",
        "read",
        "write",
        "edit",
        "glob",
        "grep",
        "web_search",
        "web_fetch",
        "request_user_input",
        "send_user",
        "channel_send",
        "build_space",
        "list_spaces",
        "github_issue",
    ] {
        assert!(
            unrestricted_names.contains(&expected.to_owned()),
            "missing unrestricted tool `{expected}` in {unrestricted_names:?}"
        );
    }
    assert!(!unrestricted_names.contains(&"office_space".to_owned()));

    let no_tools = names(&ctx.for_teammate(&["__no_tools__"]));
    assert!(no_tools.is_empty());
}

#[test]
fn colliding_tool_names_are_deduplicated_across_builtin_space_and_mcp_sources() {
    let registry = Arc::new(ToolRegistry::new());
    for tool in [
        FakeTool::base("bash"),
        FakeTool::base("read"),
        FakeTool::base("send_user"),
        FakeTool::core("list_spaces"),
    ] {
        registry.insert(tool);
    }
    registry.replace_source(
        ToolSource::Space("custom".into()),
        vec![
            FakeTool::space("custom", "read"),
            FakeTool::space("custom", "shared_ext"),
        ],
    );
    registry.replace_source(
        ToolSource::Mcp("github".into()),
        vec![
            FakeTool::mcp("github", "read"),
            FakeTool::mcp("github", "shared_ext"),
            FakeTool::mcp("github", "github_issue"),
        ],
    );

    let assert_unique = |list: Vec<String>, label: &str| {
        let unique: std::collections::HashSet<&String> = list.iter().collect();
        assert_eq!(
            list.len(),
            unique.len(),
            "duplicate tool names in {label}: {list:?}"
        );
    };

    let mut reg_names: Vec<String> = registry
        .definitions()
        .into_iter()
        .map(|d| d.name)
        .collect();
    reg_names.sort();
    assert_unique(reg_names, "ToolRegistry::definitions");

    let ctx = SessionToolContext::with_external(registry.enabled_tools(), registry.clone());
    assert_unique(names(&ctx.for_main()), "for_main");
    assert_unique(names(&ctx.for_teammate(&[])), "for_teammate([])");
    assert_unique(
        names(&ctx.for_teammate(&["read", "shared_ext", "github_issue"])),
        "for_teammate(explicit)",
    );
}
