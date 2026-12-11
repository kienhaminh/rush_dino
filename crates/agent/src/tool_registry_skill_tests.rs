use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};

use crate::tool_registry::{
    SessionToolContext, Tool, ToolCategory, ToolMetadata, ToolRegistry, ToolSource,
};

struct FakeTool {
    name: &'static str,
    source: ToolSource,
}

impl FakeTool {
    fn base(name: &'static str) -> Arc<dyn Tool> {
        Arc::new(Self {
            name,
            source: ToolSource::BuiltIn,
        })
    }

    fn workspace(name: &'static str) -> Arc<dyn Tool> {
        Arc::new(Self {
            name,
            source: ToolSource::BuiltIn,
        })
    }

    fn core(name: &'static str) -> Arc<dyn Tool> {
        Arc::new(Self {
            name,
            source: ToolSource::ServerCore,
        })
    }

    fn mcp(server: &str, name: &'static str) -> Arc<dyn Tool> {
        Arc::new(Self {
            name,
            source: ToolSource::Mcp(server.to_owned()),
        })
    }

    fn unlisted(name: &'static str) -> Arc<dyn Tool> {
        Arc::new(Self {
            name,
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
            source: self.source.clone(),
            max_calls_per_turn: None,
            concurrency_safe: false,
            timeout: None,
        }
    }

    async fn execute_with_context(
        &self,
        _: &crate::ToolContext,
        _: Value,
    ) -> rushdino_common::Result<String> {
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
fn normal_bots_share_main_catalog_and_live_disabled_tools() {
    let registry = Arc::new(ToolRegistry::new());
    for tool in [
        FakeTool::base("read"),
        FakeTool::workspace("write"),
        FakeTool::unlisted("contextual"),
    ] {
        registry.insert(tool);
    }
    registry.replace_source(
        ToolSource::Mcp("github".into()),
        vec![FakeTool::mcp("github", "github_issue")],
    );
    let ctx = SessionToolContext::with_external(registry.enabled_tools(), registry.clone());
    assert_eq!(
        names(&ctx.workspace()),
        ["contextual", "github_issue", "read", "write"]
    );
    registry.set_disabled(vec!["github_issue".to_owned(), "write".to_owned()]);
    assert_eq!(names(&ctx.workspace()), ["contextual", "read"]);
    let (_, turn) = ctx.workspace().for_turn(&registry);
    assert_eq!(names(&turn), ["contextual", "read"]);
    registry.set_disabled(vec![]);
    registry.insert(FakeTool::base("added_later"));
    registry.replace_source(ToolSource::Mcp("github".into()), vec![]);
    let (_, next_turn) = ctx.workspace().for_turn(&registry);
    assert_eq!(
        names(&next_turn),
        ["added_later", "contextual", "read", "write"]
    );
}

#[test]
fn colliding_tool_names_are_deduplicated_across_builtin_and_mcp_sources() {
    let registry = Arc::new(ToolRegistry::new());
    for tool in [
        FakeTool::base("bash"),
        FakeTool::base("read"),
        FakeTool::base("send_user"),
        FakeTool::core("capabilities"),
    ] {
        registry.insert(tool);
    }
    registry.replace_source(
        ToolSource::Mcp("custom".into()),
        vec![
            FakeTool::mcp("custom", "read"),
            FakeTool::mcp("custom", "shared_ext"),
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

    let mut reg_names: Vec<String> = registry.definitions().into_iter().map(|d| d.name).collect();
    reg_names.sort();
    assert_unique(reg_names, "ToolRegistry::definitions");

    let ctx = SessionToolContext::with_external(registry.enabled_tools(), registry.clone());
    assert_unique(names(&ctx.workspace()), "workspace");
}
