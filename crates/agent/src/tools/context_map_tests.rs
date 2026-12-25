use std::sync::Arc;

use serde_json::json;

use crate::{
    bot_tasks::{BotTaskStore, CreateBotTaskInput},
    tool_contract::TypedTool,
    tools::context_map::ContextMapTool,
    ToolExecutionContext,
};

#[tokio::test]
async fn context_map_tool_inspect_expand_find_and_outside_isolation() {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    let tasks = BotTaskStore::new(pool.clone());

    let blocker = tasks
        .create(CreateBotTaskInput {
            title: "Split prefix_ephemeral".into(),
            description: "Refactor crates/agent/src/engine/bootstrap.rs".into(),
            status: Some("in_progress".into()),
            assigned_agent: Some("reviewer".into()),
            ..Default::default()
        })
        .await
        .unwrap();

    let main_task = tasks
        .create(CreateBotTaskInput {
            title: "Stabilize TurnContext cache".into(),
            description: "Depends on prefix split".into(),
            status: Some("in_progress".into()),
            assigned_agent: Some("coder".into()),
            parent_id: Some(blocker.id.clone()),
            ..Default::default()
        })
        .await
        .unwrap();

    let tool = ContextMapTool::new(pool.clone());
    let team_ctx = ToolExecutionContext {
        actor_id: "coder".into(),
        internal_peer_assignment: true,
        conversation_id: Some("conv:1".into()),
        ..Default::default()
    };

    let inspected = tool
        .call(
            &team_ctx,
            serde_json::from_value(json!({
                "action": "inspect",
                "ids": [format!("task:{}", main_task.id)]
            }))
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(inspected["items"][0]["status"], "ok");
    assert_eq!(
        inspected["items"][0]["detail"]["title"],
        "Stabilize TurnContext cache"
    );

    let expanded = tool
        .call(
            &team_ctx,
            serde_json::from_value(json!({
                "action": "expand",
                "id": format!("task:{}", main_task.id),
                "mode": "causes",
                "hops": 1
            }))
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(expanded["found"], true);
    let node_ids = expanded["nodeIds"].as_array().unwrap();
    assert!(node_ids
        .iter()
        .any(|v| v.as_str() == Some(&format!("task:{}", blocker.id))));

    let found = tool
        .call(
            &team_ctx,
            serde_json::from_value(json!({
                "action": "find",
                "query": "TurnContext cache",
                "limit": 5
            }))
            .unwrap(),
        )
        .await
        .unwrap();
    assert!(found["nodeIds"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v.as_str() == Some(&format!("task:{}", main_task.id))));

    // Outside channel turn must not see internal team tasks
    let outside_ctx = ToolExecutionContext {
        actor_id: "coder".into(),
        channel_receipt_id: Some("rcpt-1".into()),
        telegram_card_dm_id: Some("tg-dm-1".into()),
        ..Default::default()
    };
    let denied = tool
        .call(
            &outside_ctx,
            serde_json::from_value(json!({
                "action": "inspect",
                "ids": [format!("task:{}", main_task.id)]
            }))
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(denied["items"][0]["status"], "not_found_or_out_of_scope");
}

#[tokio::test]
async fn team_tasks_get_records_passive_map_miss_telemetry() {
    let dir = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&dir.path().join("data.db"))
            .await
            .unwrap(),
    );
    let agent_manager = Arc::new(crate::agent_manager::AgentManager::with_pool(
        pool.clone(),
        dir.path().join("agents"),
    ));
    let mut peer = crate::agent_manager::default_main_template();
    peer.id = "coder".into();
    peer.slug = "coder".into();
    peer.is_main = false;
    agent_manager.save_bot(&peer).await.unwrap();
    let coder_id = agent_manager.resolve("coder").unwrap();

    let tasks = BotTaskStore::new(pool.clone());
    let missing_from_map = tasks
        .create(CreateBotTaskInput {
            title: "Hidden dependency card".into(),
            description: "Not placed into initial frozen snapshot".into(),
            status: Some("in_progress".into()),
            assigned_agent: Some(coder_id.clone()),
            ..Default::default()
        })
        .await
        .unwrap();

    // Freeze a snapshot for conv:miss-1 that does NOT contain missing_from_map.
    rushdino_context::save_snapshot(
        &pool,
        &rushdino_context::store::MapSnapshotRecord {
            event_key: "conv:miss-1".into(),
            bot_id: coder_id.clone(),
            algo_version: rushdino_context::ALGO_VERSION.into(),
            rendered_text: "## Context Map".into(),
            manifest: rushdino_context::MapManifest {
                algo_version: rushdino_context::ALGO_VERSION.into(),
                seed_ids: vec![],
                node_ids: vec![],
                edges: vec![],
                scores: vec![],
                suppressed_ids: vec![],
                unexpanded_counts: vec![],
            },
            token_estimate: 5,
            build_us: 10,
            created_at: "2026-12-18T03:00:00Z".into(),
        },
    )
    .await
    .unwrap();

    let message_store = Arc::new(crate::agent_message_store::AgentMessageStore::new(
        pool.clone(),
    ));
    let team_tasks_tool =
        crate::tools::team_tasks::TeamTasksTool::new(pool.clone(), message_store, agent_manager);

    let ctx = ToolExecutionContext {
        actor_id: coder_id.clone(),
        internal_peer_assignment: true,
        conversation_id: Some("conv:miss-1".into()),
        ..Default::default()
    };

    team_tasks_tool
        .call(
            &ctx,
            serde_json::from_value(json!({
                "action": "get",
                "id": missing_from_map.id
            }))
            .unwrap(),
        )
        .await
        .unwrap();

    let row: (String, Option<String>, Option<String>) = sqlx::query_as(
        "SELECT signal_kind, node_id, cut_reason
         FROM kg_map_telemetry
         WHERE event_key = 'conv:miss-1' AND bot_id = ?1",
    )
    .bind(&coder_id)
    .fetch_one(pool.as_ref())
    .await
    .unwrap();

    assert_eq!(row.0, "map_miss");
    assert_eq!(
        row.1.as_deref(),
        Some(rushdino_context::task_node_id(&missing_from_map.id).as_str())
    );
    assert_eq!(row.2.as_deref(), Some("disconnected"));
}

#[tokio::test]
async fn passive_telemetry_prefers_context_map_event_key_over_conversation_id() {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    let coder_id = uuid::Uuid::new_v4().to_string();
    let tasks = BotTaskStore::new(pool.clone());
    let task = tasks
        .create(CreateBotTaskInput {
            title: "Telemetry key test".into(),
            description: "Check event key alignment".into(),
            status: Some("in_progress".into()),
            assigned_agent: Some(coder_id.clone()),
            ..Default::default()
        })
        .await
        .unwrap();
    let task_nid = rushdino_context::task_node_id(&task.id);
    rushdino_context::save_snapshot(
        &pool,
        &rushdino_context::store::MapSnapshotRecord {
            event_key: "inbox:msg-42".into(),
            bot_id: coder_id.clone(),
            algo_version: rushdino_context::ALGO_VERSION.into(),
            rendered_text: "## Context Map".into(),
            manifest: rushdino_context::MapManifest {
                algo_version: rushdino_context::ALGO_VERSION.into(),
                seed_ids: vec![task_nid.clone()],
                node_ids: vec![task_nid.clone()],
                edges: vec![],
                scores: vec![(task_nid.clone(), 1.0)],
                suppressed_ids: vec![],
                unexpanded_counts: vec![],
            },
            token_estimate: 5,
            build_us: 10,
            created_at: "2026-12-18T03:00:00Z".into(),
        },
    )
    .await
    .unwrap();

    let ctx = ToolExecutionContext {
        actor_id: coder_id.clone(),
        internal_peer_assignment: true,
        conversation_id: Some("inbox-coder@desktop".into()),
        context_map_event_key: Some("inbox:msg-42".into()),
        ..Default::default()
    };
    crate::tools::context_map::record_passive_read(&pool, &ctx, &task_nid).await;

    let signal: String = sqlx::query_scalar(
        "SELECT signal_kind FROM kg_map_telemetry WHERE event_key = 'inbox:msg-42' AND bot_id = ?1",
    )
    .bind(&coder_id)
    .fetch_one(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(signal, "map_hit");
}

#[tokio::test]
async fn context_map_is_withheld_on_outside_channels_and_telegram_cards() {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    let tool = ContextMapTool::new(pool);

    for ctx in [
        ToolExecutionContext {
            conversation_id: Some("channel-vip".into()),
            ..Default::default()
        },
        ToolExecutionContext {
            conversation_id: Some("inbox-peer@channel-vip".into()),
            ..Default::default()
        },
        ToolExecutionContext {
            conversation_id: Some("telegram-dm:main:1:2".into()),
            telegram_card_dm_id: Some("telegram-dm:main:1:2".into()),
            ..Default::default()
        },
    ] {
        assert!(!TypedTool::offered(&tool, &ctx));
    }

    for ctx in [
        ToolExecutionContext {
            conversation_id: Some("desktop".into()),
            desktop_turn: true,
            ..Default::default()
        },
        ToolExecutionContext {
            conversation_id: Some("telegram-dm:main:1:2".into()),
            ..Default::default()
        },
        ToolExecutionContext {
            conversation_id: Some("inbox-peer@desktop".into()),
            internal_peer_assignment: true,
            ..Default::default()
        },
    ] {
        assert!(TypedTool::offered(&tool, &ctx));
    }
}
