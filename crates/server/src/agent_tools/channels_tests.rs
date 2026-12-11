use rushdino_agent::{caller::Turn, runtime_context::RootChat, tool_registry::Tool};
use rushdino_common::AppError;
use serde_json::json;

use super::*;

async fn pool() -> (tempfile::TempDir, Arc<SqlitePool>) {
    let dir = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&dir.path().join("data.db"))
            .await
            .unwrap(),
    );
    for sql in [
        "INSERT INTO bots (id, display_name) VALUES ('sales', 'Sales'), ('support', 'Support')",
        "INSERT INTO channels (id, platform, external_chat_id, kind, title, state, conversation_id) \
         VALUES ('vip', 'telegram', '-100', 'group', 'VIP', 'active', 'channel-vip')",
        "INSERT INTO channel_seats (channel_id, bot_id, role) VALUES ('vip', 'sales', 'lead'), ('vip', 'support', 'member')",
    ] {
        sqlx::query(sql).execute(pool.as_ref()).await.unwrap();
    }
    (dir, pool)
}

fn channel_turn(actor: &str) -> ToolContext {
    ToolContext {
        actor_id: actor.to_owned(),
        conversation_id: Some(format!("inbox-{actor}@channel-vip")),
        root_chat: Some(RootChat {
            session_id: Some("channel-vip".to_owned()),
            conversation_id: "channel-vip".to_owned(),
        }),
        ..Default::default()
    }
}

#[tokio::test]
async fn the_lead_keeps_the_summary_through_the_tool() {
    let (_dir, pool) = pool().await;
    let tool = ChannelSummaryTool::new(pool.clone());
    assert_eq!(tool.parameters()["additionalProperties"], false);

    let written: Value = serde_json::from_str(
        &tool
            .execute_with_context(
                &channel_turn("sales"),
                json!({ "headline": "Delivery date", "summary": "Anna wants Friday." }),
            )
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(written["channel_id"], "vip");
    assert_eq!(written["headline"], "Delivery date");

    let read: Value = serde_json::from_str(
        &tool
            .execute_with_context(&channel_turn("support"), json!({}))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(read["summary"], "Anna wants Friday.");

    let half = tool
        .execute_with_context(&channel_turn("sales"), json!({ "headline": "Only this" }))
        .await
        .unwrap_err();
    assert!(matches!(half, AppError::Validation(_)), "{half}");
    let member = tool
        .execute_with_context(
            &channel_turn("support"),
            json!({ "headline": "Mine now", "summary": "Taken over." }),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(
            member,
            AppError::Refused {
                code: "channel_lead_required",
                ..
            }
        ),
        "{member}"
    );
}

#[tokio::test]
async fn channel_roles_refuses_channel_turns_before_looking_anything_up() {
    let (_dir, pool) = pool().await;
    let tool = ChannelRolesTool::new(pool.clone(), ChannelPlatformSlot::default());
    for args in [
        json!({ "action": "set_seat", "channel_id": "vip", "bot_id": "support", "role": "lead" }),
        json!({ "action": "people", "channel_id": "missing" }),
        json!({ "action": "set_person", "platform": "telegram", "user_id": "5", "role": "staff" }),
        json!({ "action": "list" }),
    ] {
        let err = tool
            .execute_with_context(&channel_turn("main"), args.clone())
            .await
            .unwrap_err();
        assert!(
            matches!(
                err,
                AppError::Refused {
                    code: "main_operator_turn_required",
                    ..
                }
            ),
            "{args}: {err}"
        );
    }

    let main = ToolContext {
        actor_id: "main".to_owned(),
        conversation_id: Some("desktop".to_owned()),
        turn: Turn::Main,
        ..Default::default()
    };
    // Only Main with the operator is offered the tool at all.
    assert!(Tool::offered(&tool, &main));
    assert!(!Tool::offered(&tool, &channel_turn("main")));
    let changed: Value = serde_json::from_str(
        &tool
            .execute_with_context(
                &main,
                json!({ "action": "set_seat", "channel_id": "vip", "bot_id": "support", "role": "lead" }),
            )
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        changed["seats"][0],
        json!({ "bot_id": "support", "bot_name": "Support", "role": "lead" })
    );
    let listed: Value = serde_json::from_str(
        &tool
            .execute_with_context(&main, json!({ "action": "list" }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(listed["channels"][0]["channel_id"], "vip");
}
