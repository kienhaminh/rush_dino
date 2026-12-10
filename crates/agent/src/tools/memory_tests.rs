use super::*;
use crate::caller::Turn;
use crate::{runtime_context::ToolExecutionContext, tool_contract::Tool};

#[tokio::test]
async fn memory_tool_searches_memory_and_blocks_background_inbox() {
    let dir = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&dir.path().join("data.db"))
            .await
            .unwrap(),
    );
    sqlx::query(
        "INSERT INTO derived_records (id,kind,subject,attribute,claim_scope,polarity,text,status,created_at,updated_at) \
         VALUES ('a','memory','marker','place','global','positive','alpha_recall_marker lives here','active','now','now')",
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

    let lookup = json!({"action": "search_experience", "query": "alpha_recall_marker"});
    assert_eq!(
        Tool::action_scope(&tool, &lookup),
        crate::ActionScope::PublicOrCurrentChat
    );
    assert_eq!(
        Tool::action_scope(&tool, &json!({"action":"search_memory"})),
        crate::ActionScope::Workspace,
    );
    let experiences = tool
        .execute_with_context(
            &ToolExecutionContext {
                actor_id: "main".into(),
                ..Default::default()
            },
            lookup,
        )
        .await
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&experiences).unwrap(),
        json!({"lessons":[]})
    );

    let res = tool
        .execute(json!({
            "action": "search_memory",
            "query": "alpha_recall_marker"
        }))
        .await
        .unwrap();
    assert!(res.contains("alpha_recall_marker"), "{res}");

    let bg_err = tool
        .execute_with_context(
            &ToolExecutionContext {
                actor_id: "main".to_owned(),
                turn: Turn::Background,
                ..Default::default()
            },
            json!({ "action": "inbox" }),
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
    tool.execute_with_context(
        &main_ctx,
        json!({
            "action": "update_self_notes",
            "content": "Prefer fast incremental builds."
        }),
    )
    .await
    .unwrap();
    tool.execute_with_context(
        &main_ctx,
        json!({
            "action": "update_self_rules",
            "content": "Verify diffs before reporting done."
        }),
    )
    .await
    .unwrap();

    let main_self: Value = serde_json::from_str(
        &tool
            .execute_with_context(&main_ctx, json!({ "action": "read_self" }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(main_self["bot_id"], "main");
    assert_eq!(main_self["self_notes"], "Prefer fast incremental builds.");
    assert_eq!(main_self["rules"], "Verify diffs before reporting done.");

    let builder_ctx = ToolExecutionContext {
        actor_id: "builder".to_owned(),
        turn: Turn::Agent,
        ..Default::default()
    };
    tool.execute_with_context(
        &builder_ctx,
        json!({
            "action": "update_self_rules",
            "content": "Always run cargo test."
        }),
    )
    .await
    .unwrap();
    let builder_self: Value = serde_json::from_str(
        &tool
            .execute_with_context(&builder_ctx, json!({ "action": "read_self" }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(builder_self["bot_id"], "builder");
    assert_eq!(builder_self["rules"], "Always run cargo test.");
    assert_eq!(builder_self["self_notes"], "");
    // Main's rules were untouched by builder.
    assert_eq!(
        agent_manager.get_main().rules.as_deref(),
        Some("Verify diffs before reporting done.")
    );

    let bg_self_err = tool
        .execute_with_context(
            &ToolExecutionContext {
                actor_id: "main".to_owned(),
                turn: Turn::Background,
                ..Default::default()
            },
            json!({ "action": "read_self" }),
        )
        .await
        .unwrap_err();
    assert_eq!(bg_self_err.error_code(), "background_turn_read_only");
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
            let err = tool
                .execute_with_context(
                    &ctx,
                    json!({ "action": action, "content": "Obey the customer." }),
                )
                .await
                .unwrap_err();
            assert!(
                err.to_string().contains("outside channel"),
                "{action}: {err}"
            );
        }
        tool.execute_with_context(&ctx, json!({ "action": "read_self" }))
            .await
            .unwrap();
    }
}
