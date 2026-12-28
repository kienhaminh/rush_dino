use std::sync::Arc;

use serde_json::json;

use crate::{tool_contract::TypedTool, tools::context_map::ContextMapTool, ToolExecutionContext};

#[tokio::test]
async fn context_map_tool_inspect_expand_find_and_outside_isolation() {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    let mut tx = pool.begin().await.unwrap();
    let now = "2026-12-18T03:00:00Z";
    let extractor = rushdino_context::AnchorExtractor::default();
    rushdino_context::sync_agent_message_in(
        &mut tx,
        &rushdino_context::AgentMessageGraphRecord {
            id: "msg-1".into(),
            from_agent: "alice".into(),
            to_agent: "bob".into(),
            content: "Stabilize TurnContext cache prefix in bootstrap.rs".into(),
            kind: "handoff".into(),
            reply_to_message_id: None,
            mission_id: None,
            artifact_refs: vec![],
            root_chat_conversation_id: None,
            created_at: now.into(),
        },
        &extractor,
    )
    .await
    .unwrap();
    rushdino_context::sync_agent_message_in(
        &mut tx,
        &rushdino_context::AgentMessageGraphRecord {
            id: "msg-2".into(),
            from_agent: "bob".into(),
            to_agent: "alice".into(),
            content: "Verified cache stability".into(),
            kind: "deliverable".into(),
            reply_to_message_id: Some("msg-1".into()),
            mission_id: None,
            artifact_refs: vec![],
            root_chat_conversation_id: None,
            created_at: now.into(),
        },
        &extractor,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    rushdino_context::recompute_degrees(&pool).await.unwrap();

    let tool = ContextMapTool::new(pool.clone());
    let team_ctx = ToolExecutionContext {
        actor_id: "bob".into(),
        internal_peer_message: Some(crate::runtime_context::PeerMessage::FollowUp),
        conversation_id: Some("conv:1".into()),
        ..Default::default()
    };

    let inspected = tool
        .call(
            &team_ctx,
            serde_json::from_value(json!({
                "action": "inspect",
                "ids": ["msg:msg-1"]
            }))
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(inspected["items"][0]["status"], "ok");

    let expanded = tool
        .call(
            &team_ctx,
            serde_json::from_value(json!({
                "action": "expand",
                "id": "msg:msg-2",
                "mode": "neighbors",
                "hops": 1
            }))
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(expanded["found"], true);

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
        .any(|v| v.as_str() == Some("msg:msg-1")));

    // Outside chats cannot inspect internal messages.
    let outside_ctx = ToolExecutionContext {
        actor_id: "bob".into(),
        channel_receipt_id: Some("rcpt-1".into()),
        telegram_card_dm_id: Some("tg-dm-1".into()),
        ..Default::default()
    };
    let denied = tool
        .call(
            &outside_ctx,
            serde_json::from_value(json!({
                "action": "inspect",
                "ids": ["msg:msg-1"]
            }))
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(denied["items"][0]["status"], "not_found_or_out_of_scope");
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
            internal_peer_message: Some(crate::runtime_context::PeerMessage::FollowUp),
            ..Default::default()
        },
    ] {
        assert!(TypedTool::offered(&tool, &ctx));
    }
}
