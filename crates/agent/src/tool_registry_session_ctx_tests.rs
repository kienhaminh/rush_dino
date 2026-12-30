use super::*;
use crate::engine::context::tools as context_tools;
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
        crate::tool_catalog::lookup(self.n).map_or("fake", |spec| spec.description)
    }
    fn parameters(&self) -> Value {
        // The channel policy filters the registered memory schema in place.
        if self.n == "memory" {
            return crate::tool_catalog::parameters::<crate::tools::memory::MemoryTool>();
        }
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
        if self.n == "bash" {
            return crate::tool_catalog::parameters::<crate::tools::bash::ShellExecTool>();
        }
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
fn prompt_guides_follow_their_own_offered_schema_once() {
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
    let session = SessionToolContext::new(tools);
    let descriptions = |session: &SessionToolContext| {
        context_tools::preview(session, &ToolContext::default())
            .into_iter()
            .map(|def| def.description)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        descriptions(&session),
        ["guided\nBash guide.", "guided", "guided\nWrite guide."]
    );
    assert_eq!(
        descriptions(&session.restricted_to(&["read", "write"])),
        ["guided", "guided\nWrite guide."]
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
        context_tools::preview(&session, ctx)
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

#[tokio::test]
async fn telegram_omits_widgets_and_attachments_from_send_user() {
    let pool = sqlx::SqlitePool::connect_lazy("sqlite::memory:").unwrap();
    let tools: Vec<Arc<dyn Tool>> = vec![Arc::new(crate::tools::send_user::SendUserTool::new(
        Arc::new(pool),
    ))];
    let session = SessionToolContext::new(tools);
    let shape = |ctx: &crate::tool_contract::ToolContext| {
        let defs = context_tools::preview(&session, ctx);
        let send = defs.iter().find(|d| d.name == "send_user").unwrap();
        let mut fields: Vec<String> = send.parameters["properties"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        fields.sort();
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
            vec!["send_user".into()],
            vec![
                "attachments".into(),
                "choices".into(),
                "final".into(),
                "text".into(),
                "ui".into()
            ]
        )
    );
    let telegram = crate::tool_contract::ToolContext {
        conversation_id: Some("telegram-dm:main:1:2".into()),
        ..Default::default()
    };
    assert_eq!(
        shape(&telegram),
        (
            vec!["send_user".into()],
            vec!["final".into(), "text".into()]
        )
    );
}

#[tokio::test]
async fn workspace_keeps_bash_stable_and_omits_its_guide_in_file_chats() {
    let tools: Vec<Arc<dyn Tool>> = vec![
        Arc::new(GuidedTool {
            n: "web_fetch",
            guide: None,
        }),
        Arc::new(GuidedTool {
            n: "bash",
            guide: Some("Bash guide."),
        }),
    ];
    let session = SessionToolContext::new(tools).workspace();
    for space_binding in [
        crate::space_binding::SpaceBinding::None,
        crate::space_binding::SpaceBinding::desktop("space-file-demo"),
    ] {
        let file_chat = space_binding.is_desktop_space();
        let ctx = ToolContext {
            space_binding,
            ..Default::default()
        };
        let (cli_registry, mut cli_turn) = session.for_turn(&ToolRegistry::new());
        let cli = context_tools::prepare(&mut cli_turn, &ctx, &cli_registry, false).await;
        assert_eq!(menu_names(&cli), ["bash", "web_fetch"]);
        assert!(cli_registry.get("tool_search").is_none());
        let bash = &cli.initial()[0];
        assert_eq!(
            bash.parameters["properties"].get("widen").is_none(),
            file_chat
        );

        let (registry, mut turn) = session.for_turn(&ToolRegistry::new());
        let menu = context_tools::prepare(&mut turn, &ctx, &registry, true).await;
        let initial = menu.definitions();
        assert_eq!(initial.len(), 2);
        assert_eq!(initial[0].name, "bash");
        assert_eq!(initial[1].name, "tool_search");
        assert!(!initial[1].description.contains("Bash guide."));
        let search = registry.get("tool_search").unwrap();
        for _ in 0..2 {
            search.execute(json!({"query": "web_fetch"})).await.unwrap();
            let loaded = menu.definitions();
            assert_eq!(loaded.len(), 3);
            assert_eq!(loaded[0].description, initial[0].description);
            assert_eq!(loaded[0].name, "bash");
            assert_eq!(loaded[0].parameters, bash.parameters);
            assert_eq!(loaded[0].description, bash.description);
            assert_eq!(
                loaded[0].description.matches("Bash guide.").count(),
                usize::from(!file_chat)
            );
            assert_eq!(loaded[2].name, "web_fetch");
            assert_eq!(loaded[2].description, "guided");
        }
    }
}

fn workspace_menu() -> SessionToolContext {
    let tools = [
        "bash",
        "group_chat",
        "memory",
        "read",
        "send_user",
        "skills",
        "space",
        "update_plan",
    ]
    .into_iter()
    .map(|n| Arc::new(FakeTool { n }) as Arc<dyn Tool>)
    .collect();
    SessionToolContext::new(tools).workspace()
}

fn menu_names(menu: &crate::tool_search::TurnTools) -> Vec<String> {
    menu.definitions().into_iter().map(|def| def.name).collect()
}

#[tokio::test]
async fn workspace_starts_with_skills_and_only_the_tools_for_this_conversation() {
    let session = workspace_menu();
    let initial = async |ctx: ToolContext| {
        let (registry, mut turn) = session.for_turn(&ToolRegistry::new());
        let menu = context_tools::prepare(&mut turn, &ctx, &registry, true).await;
        let defs = menu.definitions();
        let search = defs.last().unwrap();
        assert_eq!(search.name, "tool_search");
        assert!(!search.description.contains("skills"));
        menu_names(&menu)
    };
    for (actor, main) in [("main", true), ("writer", false)] {
        let desktop = ToolContext {
            actor_id: actor.into(),
            actor_is_main: main,
            desktop_turn: true,
            ..Default::default()
        };
        assert_eq!(
            initial(desktop).await,
            [
                "bash",
                "read",
                "send_user",
                "skills",
                "update_plan",
                "tool_search"
            ]
        );
        let dm = format!("telegram-dm:{actor}:1:2");
        let paired = ToolContext {
            actor_id: actor.into(),
            actor_is_main: main,
            conversation_id: Some(if main {
                dm.clone()
            } else {
                format!("inbox-{actor}@{dm}")
            }),
            operator_chat_id: Some(dm),
            ..Default::default()
        };
        assert_eq!(
            initial(paired).await,
            [
                "bash",
                "memory",
                "read",
                "send_user",
                "skills",
                "update_plan",
                "tool_search"
            ]
        );
    }
    let group_file = ToolContext {
        conversation_id: Some("group:project:writer".into()),
        space_binding: crate::space_binding::SpaceBinding::desktop("space-file-demo"),
        ..Default::default()
    };
    assert_eq!(
        initial(group_file).await,
        [
            "bash",
            "group_chat",
            "read",
            "skills",
            "space",
            "update_plan",
            "tool_search"
        ]
    );
    for id in ["heartbeat:writer", "inbox-writer@telegram-dm:main:1:2"] {
        let ctx = ToolContext {
            conversation_id: Some(id.into()),
            ..Default::default()
        };
        assert_eq!(
            initial(ctx).await,
            ["bash", "read", "skills", "update_plan", "tool_search"]
        );
    }
}

#[tokio::test]
async fn workspace_search_lists_only_deferred_enabled_tools_and_appends_them_in_order() {
    let registry = ToolRegistry::new();
    registry.set_disabled(vec!["skills".into(), "space".into()]);
    let (registry, mut turn) = workspace_menu().for_turn(&registry);
    let ctx = ToolContext {
        desktop_turn: true,
        ..Default::default()
    };
    let menu = context_tools::prepare(&mut turn, &ctx, &registry, true).await;
    let search = registry.get("tool_search").unwrap();
    let listing: Value =
        serde_json::from_str(&search.execute(json!({"query":"*"})).await.unwrap()).unwrap();
    assert_eq!(listing["available"], json!(["group_chat", "memory"]));
    let initial = menu.definitions();
    assert!(initial
        .last()
        .unwrap()
        .description
        .ends_with("Deferred: group_chat memory"));
    assert_eq!(
        menu_names(&menu),
        ["bash", "read", "send_user", "update_plan", "tool_search"]
    );
    search
        .execute(json!({"query":"memory, group_chat"}))
        .await
        .unwrap();
    assert_eq!(menu.definitions()[4].description, initial[4].description);
    assert_eq!(
        menu_names(&menu),
        [
            "bash",
            "read",
            "send_user",
            "update_plan",
            "tool_search",
            "memory",
            "group_chat"
        ]
    );
}

#[tokio::test]
async fn outside_channels_and_telegram_cards_keep_their_restricted_fixed_menus() {
    for ctx in [
        ToolContext {
            conversation_id: Some("channel-public".into()),
            ..Default::default()
        },
        ToolContext {
            telegram_card_dm_id: Some("telegram-dm:main:1:2".into()),
            ..Default::default()
        },
    ] {
        let (registry, mut turn) = workspace_menu().for_turn(&ToolRegistry::new());
        let menu = context_tools::prepare(&mut turn, &ctx, &registry, true).await;
        if ctx.telegram_card_dm_id.is_some() {
            assert!(menu_names(&menu).is_empty());
            continue;
        }
        assert_eq!(menu_names(&menu), ["memory", "read"]);
        assert_eq!(
            menu.definitions()[0].parameters["properties"]["action"]["enum"],
            json!(["search", "save", "update", "forget"])
        );
        assert!(registry.get("tool_search").is_none());
    }
}

#[test]
fn artifact_chat_keeps_only_a_shell_for_checks_for_main_and_peers() {
    let available = [
        "bash",
        "computer_use",
        "runtime",
        "build",
        "space",
        "read",
        "generate_image",
        "view_image",
    ];
    let tools = available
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
        let names = context_tools::preview(&session, &ctx)
            .into_iter()
            .map(|t| t.name)
            .collect::<Vec<_>>();
        assert_eq!(names, ["bash", "read", "space"]);
    }
    assert_eq!(
        context_tools::preview(&session, &ToolContext::default()).len(),
        available.len()
    );
}

#[tokio::test]
async fn a_tool_kept_on_demand_is_in_no_starting_menu_and_comes_when_searched_for() {
    let registry = ToolRegistry::new();
    let tools: Vec<Arc<dyn Tool>> = ["read", "space", "video"]
        .into_iter()
        .map(|n| Arc::new(FakeTool { n }) as Arc<dyn Tool>)
        .collect();
    let mut session = SessionToolContext::new(tools);
    let ctx = crate::tool_contract::ToolContext::default();
    // A turn that cannot search does not get it in any other way.
    assert_eq!(
        menu_names(&context_tools::prepare(&mut session, &ctx, &registry, true).await),
        ["read", "space"]
    );

    let mut workspace = session.workspace();
    registry.set_disabled(vec!["tool_search".into()]);
    assert_eq!(
        menu_names(&context_tools::prepare(&mut workspace, &ctx, &registry, true).await),
        ["read", "space"]
    );
    registry.set_disabled(vec![]);
    let menu = context_tools::prepare(&mut workspace, &ctx, &registry, true).await;
    assert_eq!(menu_names(&menu), ["read", "tool_search"]);
    assert!(menu.definitions()[1]
        .description
        .ends_with("Deferred: space video"));
    let search = registry.get("tool_search").unwrap();
    let found = search
        .execute(json!({"query": "watch a video"}))
        .await
        .unwrap();
    assert!(found.contains("video"), "{found}");
    assert_eq!(menu_names(&menu), ["read", "tool_search", "video"]);
}

#[tokio::test]
async fn turn_tools_keeps_history_in_search_for_stable_prefix() {
    let tools: Vec<Arc<dyn Tool>> = ["read", "history", "group_chat"]
        .into_iter()
        .map(|n| Arc::new(FakeTool { n }) as Arc<dyn Tool>)
        .collect();
    let mut session = SessionToolContext::new(tools).workspace();
    let ctx = crate::tool_contract::ToolContext::default();
    let fresh_registry = ToolRegistry::new();
    let defs = context_tools::prepare(&mut session, &ctx, &fresh_registry, true)
        .await
        .definitions();
    let names: Vec<&str> = defs.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, ["read", "tool_search"]);
    assert!(defs[1]
        .description
        .ends_with("Deferred: group_chat history"));
    let search = fresh_registry.get("tool_search").unwrap();
    let listing = search.execute(json!({"query": "*"})).await.unwrap();
    let listing: Value = serde_json::from_str(&listing).unwrap();
    assert_eq!(listing["available"], json!(["group_chat", "history"]));
}
