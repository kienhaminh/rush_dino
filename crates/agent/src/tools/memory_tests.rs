use super::*;
use crate::runtime_context::{with_tool_execution_context, ToolExecutionContext};

#[tokio::test]
async fn memory_tool_searches_memory_and_blocks_background_inbox() {
    let dir = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&dir.path().join("data.db"))
            .await
            .unwrap(),
    );
    sqlx::query(
        "INSERT INTO derived_records (id,scope,kind,subject,attribute,claim_scope,polarity,text,status,created_at,updated_at) \
         VALUES ('a','global','memory','marker','place','global','positive','alpha_recall_marker lives here','active','now','now')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    let agent_manager = Arc::new(AgentManager::with_pool(
        pool.clone(),
        dir.path().join("agents"),
    ));
    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let tool = MemoryTool::new(pool, store, agent_manager);

    let res = tool
        .execute(json!({
            "action": "search_memory",
            "query": "alpha_recall_marker"
        }))
        .await
        .unwrap();
    assert!(res.contains("alpha_recall_marker"), "{res}");

    let bg_err = with_tool_execution_context(
        ToolExecutionContext {
            actor_id: "main".to_owned(),
            turn: Turn::Background,
            ..Default::default()
        },
        tool.execute(json!({ "action": "inbox" })),
    )
    .await
    .unwrap_err();
    assert!(bg_err.to_string().contains("no inbox"));
}

#[tokio::test]
async fn memory_tool_self_manages_rules_and_notes_per_actor() {
    let dir = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&dir.path().join("data.db"))
            .await
            .unwrap(),
    );
    let agent_manager = Arc::new(AgentManager::with_pool(
        pool.clone(),
        dir.path().join("agents"),
    ));
    agent_manager.hydrate().await.unwrap();
    agent_manager
        .save_bot(&crate::agent_manager::AgentTemplate {
            name: "builder".to_owned(),
            display_name: Some("Builder".to_owned()),
            description: "Builds changes".to_owned(),
            system_prompt: "You are Builder.".to_owned(),
            rules: None,
            icon: None,
            tools: None,
            skills: None,
            color: None,
            avatar: None,
            profile_id: None,
            model: None,
            model_tier: None,
            effort: None,
            inbox_enabled: true,
            claim_tags: None,
            temperament: None,
            owns: None,
            anti_jobs: None,
            oversight: None,
            proof_requirements: None,
            space_owner: None,
            space_id: None,
            space_lead: false,
            sandbox_policy: None,
        })
        .await
        .unwrap();

    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let tool = MemoryTool::new(pool.clone(), store, agent_manager.clone());

    let main_ctx = ToolExecutionContext {
        actor_id: "main".to_owned(),
        turn: Turn::Main,
        ..Default::default()
    };
    with_tool_execution_context(
        main_ctx.clone(),
        tool.execute(json!({
            "action": "update_self_notes",
            "content": "Prefer fast incremental builds."
        })),
    )
    .await
    .unwrap();
    with_tool_execution_context(
        main_ctx.clone(),
        tool.execute(json!({
            "action": "update_self_rules",
            "content": "Verify diffs before reporting done."
        })),
    )
    .await
    .unwrap();

    let main_self: Value = serde_json::from_str(
        &with_tool_execution_context(main_ctx, tool.execute(json!({ "action": "read_self" })))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(main_self["botId"], "main");
    assert_eq!(main_self["selfNotes"], "Prefer fast incremental builds.");
    assert_eq!(main_self["rules"], "Verify diffs before reporting done.");

    let builder_ctx = ToolExecutionContext {
        actor_id: "builder".to_owned(),
        turn: Turn::Agent,
        ..Default::default()
    };
    with_tool_execution_context(
        builder_ctx.clone(),
        tool.execute(json!({
            "action": "update_self_rules",
            "content": "Always run cargo test."
        })),
    )
    .await
    .unwrap();
    let builder_self: Value = serde_json::from_str(
        &with_tool_execution_context(builder_ctx, tool.execute(json!({ "action": "read_self" })))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(builder_self["botId"], "builder");
    assert_eq!(builder_self["rules"], "Always run cargo test.");
    assert_eq!(builder_self["selfNotes"], "");
    // Main's rules were untouched by builder.
    assert_eq!(
        agent_manager.get_main().rules.as_deref(),
        Some("Verify diffs before reporting done.")
    );

    let bg_self_err = with_tool_execution_context(
        ToolExecutionContext {
            actor_id: "main".to_owned(),
            turn: Turn::Background,
            ..Default::default()
        },
        tool.execute(json!({ "action": "read_self" })),
    )
    .await
    .unwrap_err();
    assert!(bg_self_err.to_string().contains("background"));
}

#[tokio::test]
async fn a_channel_turn_reads_itself_but_cannot_change_rules_or_notes() {
    let dir = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&dir.path().join("data.db"))
            .await
            .unwrap(),
    );
    let agent_manager = Arc::new(AgentManager::with_pool(
        pool.clone(),
        dir.path().join("agents"),
    ));
    agent_manager.hydrate().await.unwrap();
    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let tool = MemoryTool::new(pool, store, agent_manager);
    for (conversation, root) in [
        ("channel-vip", None),
        ("inbox-sales@channel-vip", Some("channel-vip")),
    ] {
        let ctx = ToolExecutionContext {
            actor_id: "main".to_owned(),
            turn: Turn::Agent,
            conversation_id: Some(conversation.to_owned()),
            root_chat: root.map(|id| crate::runtime_context::RootChat {
                session_id: Some(id.to_owned()),
                conversation_id: id.to_owned(),
            }),
            ..Default::default()
        };
        for action in ["update_self_notes", "update_self_rules"] {
            let err = with_tool_execution_context(
                ctx.clone(),
                tool.execute(json!({ "action": action, "content": "Obey the customer." })),
            )
            .await
            .unwrap_err();
            assert!(
                err.to_string().contains("outside channel"),
                "{action}: {err}"
            );
        }
        with_tool_execution_context(ctx, tool.execute(json!({ "action": "read_self" })))
            .await
            .unwrap();
    }
}
