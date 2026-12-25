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
    assert_eq!(
        ctx.active_prompt_guides(&crate::space_binding::SpaceBinding::None),
        ["Bash guide.", "Write guide."]
    );
    assert_eq!(
        ctx.restricted_to(&["read", "write"])
            .active_prompt_guides(&crate::space_binding::SpaceBinding::None),
        ["Write guide."]
    );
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

struct ChannelOnlyTool;

#[async_trait]
impl Tool for ChannelOnlyTool {
    fn name(&self) -> &str {
        "channel_only"
    }
    fn description(&self) -> &str {
        "channel only"
    }
    fn parameters(&self) -> Value {
        json!({})
    }
    fn offered(&self, ctx: &crate::tool_contract::ToolContext) -> bool {
        ctx.channel_receipt_id.is_some()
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
fn a_turn_offers_only_the_tools_that_fit_it() {
    let tools: Vec<Arc<dyn Tool>> =
        vec![Arc::new(FakeTool { n: "read" }), Arc::new(ChannelOnlyTool)];
    let session = SessionToolContext::new(tools);
    let names = |ctx: &crate::tool_contract::ToolContext| {
        session
            .offered_definitions(ctx)
            .into_iter()
            .map(|d| d.name)
            .collect::<Vec<_>>()
    };
    let desktop = crate::tool_contract::ToolContext::default();
    let channel = crate::tool_contract::ToolContext {
        channel_receipt_id: Some("receipt".into()),
        ..Default::default()
    };
    assert_eq!(names(&desktop), ["read"]);
    assert_eq!(names(&channel), ["channel_only", "read"]);
    assert_eq!(session.active_definitions().len(), 2);
}

struct SendUserShape;

#[async_trait]
impl Tool for SendUserShape {
    fn name(&self) -> &str {
        "send_user"
    }
    fn description(&self) -> &str {
        "send"
    }
    fn parameters(&self) -> Value {
        json!({"type": "object", "properties": {"text": {"type": "string"}, "ui": {"type": "string"}}})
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
fn a_telegram_turn_gets_no_widgets() {
    let tools: Vec<Arc<dyn Tool>> = vec![
        Arc::new(SendUserShape),
        Arc::new(crate::tools::render_ui::RenderUiTool),
    ];
    let session = SessionToolContext::new(tools);
    let shape = |ctx: &crate::tool_contract::ToolContext| {
        let defs = session.offered_definitions(ctx);
        let send = defs.iter().find(|d| d.name == "send_user").unwrap();
        let fields: Vec<String> = send.parameters["properties"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        let names: Vec<String> = defs.into_iter().map(|d| d.name).collect();
        (names, fields)
    };
    let desktop = crate::tool_contract::ToolContext {
        conversation_id: Some("desktop".into()),
        ..Default::default()
    };
    assert_eq!(
        shape(&desktop),
        (
            vec!["render_ui".into(), "send_user".into()],
            vec!["text".into(), "ui".into()]
        )
    );
    let telegram = crate::tool_contract::ToolContext {
        conversation_id: Some("telegram-dm:main:1:2".into()),
        ..Default::default()
    };
    assert_eq!(
        shape(&telegram),
        (vec!["send_user".into()], vec!["text".into()])
    );
}

#[test]
fn workspace_omits_legacy_tool_guides() {
    let tools: Vec<Arc<dyn Tool>> = vec![
        Arc::new(GuidedTool {
            n: "write",
            guide: Some("Write guide."),
        }),
        Arc::new(GuidedTool {
            n: "bash",
            guide: Some("Bash guide."),
        }),
    ];
    let session = SessionToolContext::new(tools);
    assert_eq!(
        session
            .workspace()
            .active_prompt_guides(&crate::space_binding::SpaceBinding::None),
        ["Bash guide."]
    );
    assert!(session
        .workspace()
        .active_prompt_guides(&crate::space_binding::SpaceBinding::desktop(
            "space-file-demo"
        ))
        .is_empty());
    assert_eq!(
        session
            .restricted_to(&["write"])
            .active_prompt_guides(&crate::space_binding::SpaceBinding::None),
        ["Write guide."]
    );
}

#[test]
fn artifact_chat_omits_command_tools_for_main_and_peers() {
    let tools = [
        "bash",
        "git_remote",
        "github",
        "build",
        "space",
        "read",
        "edit",
        "write",
    ]
    .into_iter()
    .map(|n| Arc::new(FakeTool { n }) as Arc<dyn Tool>)
    .collect();
    let session = SessionToolContext::new(tools);
    for actor_is_main in [true, false] {
        let ctx = ToolContext {
            actor_is_main,
            mission_id: Some("space-file-x".into()),
            space_binding: crate::space_binding::SpaceBinding::desktop("space-file-x"),
            ..Default::default()
        };
        let names = session
            .offered_definitions(&ctx)
            .into_iter()
            .map(|t| t.name)
            .collect::<Vec<_>>();
        assert_eq!(names, ["edit", "read", "space", "write"]);
    }
    assert_eq!(
        session.offered_definitions(&ToolContext::default()).len(),
        8
    );
}

#[tokio::test]
async fn a_tool_kept_on_demand_is_in_no_starting_menu_and_comes_when_searched_for() {
    let registry = ToolRegistry::new();
    let tools: Vec<Arc<dyn Tool>> = ["read", "space", "video"]
        .into_iter()
        .map(|n| Arc::new(FakeTool { n }) as Arc<dyn Tool>)
        .collect();
    let session = SessionToolContext::new(tools);
    let ctx = crate::tool_contract::ToolContext::default();
    let names = |menu: &crate::tool_search::TurnTools| {
        let defs = menu.definitions();
        defs.into_iter().map(|d| d.name).collect::<Vec<_>>()
    };
    // A turn that cannot search does not get it in any other way.
    assert_eq!(
        names(&session.turn_tools(&ctx, &registry)),
        ["read", "space"]
    );

    let menu = session.workspace().turn_tools(&ctx, &registry);
    assert_eq!(names(&menu), ["read", "tool_search"]);
    assert!(menu.definitions()[1].description.contains("with video"));
    let search = registry.get("tool_search").unwrap();
    let found = search
        .execute(json!({"query": "watch a video"}))
        .await
        .unwrap();
    assert!(found.contains("video"), "{found}");
    assert_eq!(names(&menu), ["read", "tool_search", "video"]);
}

#[test]
fn turn_tools_keeps_context_map_and_handoff_read_in_search_for_stable_prefix() {
    let tools: Vec<Arc<dyn Tool>> = ["read", "context_map", "context_handoff_read", "team_tasks"]
        .into_iter()
        .map(|n| Arc::new(FakeTool { n }) as Arc<dyn Tool>)
        .collect();
    let session = SessionToolContext::new(tools).workspace();
    let ctx = crate::tool_contract::ToolContext::default();
    let fresh_registry = ToolRegistry::new();
    let defs = session.turn_tools(&ctx, &fresh_registry).definitions();
    let names: Vec<&str> = defs.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, ["read", "tool_search"]);
    assert!(
        defs[1].description.contains("context_map"),
        "tool_search should advertise context_map: {}",
        defs[1].description
    );
}
