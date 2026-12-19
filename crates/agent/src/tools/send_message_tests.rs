use super::SendUserTool;
use crate::{
    caller::Turn, engine::present_message::PresentMessageResult,
    runtime_context::ToolExecutionContext, tool_registry::Tool,
};
use serde_json::json;
use std::sync::Arc;

async fn test_pool() -> Arc<sqlx::SqlitePool> {
    Arc::new(rushdino_common::test_db::memory_pool().await.unwrap())
}

fn context() -> ToolExecutionContext {
    ToolExecutionContext {
        actor_id: "main".into(),
        session_id: None,
        conversation_id: Some("chat-1".into()),
        run_id: Some("run-1".into()),
        delegation_depth: 0,
        workspace_override: None,
        workspace_fenced: false,
        root_run_id: None,
        root_chat: None,
        parent_context: None,
        turn: Turn::Main,
        ..Default::default()
    }
}
#[tokio::test]
async fn send_user_records_notification_and_returns_presentation_envelope() {
    let pool = test_pool().await;
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,conversation_id,title,provider,model,created_at,updated_at) VALUES('run-desktop-1','assistant','running','desktop','test','p','m','now','now')")
        .execute(&*pool).await.unwrap();

    let tool = SendUserTool::new(pool.clone());
    let ctx = ToolExecutionContext {
        conversation_id: Some("desktop".into()),
        run_id: Some("run-desktop-1".into()),
        ..context()
    };
    let encoded = tool
        .execute_with_context(&ctx, json!({"text": "  Đã kiểm tra xong cấu hình.  "}))
        .await
        .unwrap();

    let decoded = PresentMessageResult::decode(&encoded)
        .unwrap()
        .expect("send_user returns a PresentMessageResult envelope");
    assert_eq!(
        decoded.rich_content.fallback_text,
        "Đã kiểm tra xong cấu hình."
    );
    assert!(decoded.output.contains("\"status\":\"sent\""));

    let stored_texts: Vec<String> = sqlx::query_scalar(
        "SELECT text FROM user_notifications WHERE conversation_id='desktop' AND run_id='run-desktop-1'",
    )
    .fetch_all(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(stored_texts, vec!["Đã kiểm tra xong cấu hình."]);
    sqlx::query("UPDATE runtime_runs SET abort_requested=1 WHERE id='run-desktop-1'")
        .execute(&*pool)
        .await
        .unwrap();
    assert!(tool
        .execute_with_context(&ctx, json!({"text":"too late"}))
        .await
        .is_err());
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM user_notifications WHERE run_id='run-desktop-1'")
            .fetch_one(&*pool)
            .await
            .unwrap();
    assert_eq!(
        count, 1,
        "delivered progress remains, late progress is refused"
    );
}

#[tokio::test]
async fn channel_notification_matches_the_plain_text_final_with_its_source() {
    let pool = test_pool().await;
    let ctx = ToolExecutionContext {
        conversation_id: Some("channel-group".into()),
        ..context()
    };
    sqlx::query("INSERT INTO conversations(id,title,source,created_at,updated_at) VALUES('channel-group','Group','channel','now','now')")
        .execute(&*pool).await.unwrap();
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,conversation_id,title,provider,model,created_at,updated_at) VALUES('run-1','assistant','running','channel-group','test','p','m','now','now')")
        .execute(&*pool).await.unwrap();
    let sent = SendUserTool::new(pool.clone())
        .execute_with_context(
            &ctx,
            json!({"text":"Đây là [nguồn](https://example.org/news).","final":true}),
        )
        .await
        .unwrap();
    let reply = PresentMessageResult::decode(&sent).unwrap().unwrap();
    let notification: String =
        sqlx::query_scalar("SELECT text FROM user_notifications WHERE run_id='run-1'")
            .fetch_one(&*pool)
            .await
            .unwrap();
    assert_eq!(notification, "Đây là nguồn (https://example.org/news).");
    assert_eq!(notification, reply.rich_content.fallback_text);
}

#[tokio::test]
async fn send_user_works_for_peer_bots_and_rejects_background_turns() {
    let pool = test_pool().await;
    sqlx::query("INSERT INTO conversations(id,title,kind,source,created_at,updated_at) VALUES('inbox:writer:op','writer: inbox','agent','inbox','now','now')")
        .execute(&*pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,conversation_id,title,provider,model,created_at,updated_at) VALUES('run-peer-1','assistant','running','inbox:writer:op','test','p','m','now','now')")
        .execute(&*pool)
        .await
        .unwrap();

    let tool = SendUserTool::new(pool.clone());
    let peer_ctx = ToolExecutionContext {
        actor_id: "writer".into(),
        conversation_id: Some("inbox:writer:op".into()),
        run_id: Some("run-peer-1".into()),
        turn: Turn::Agent,
        ..context()
    };
    let encoded = tool
        .execute_with_context(&peer_ctx, json!({"text": "Peer progress update."}))
        .await
        .unwrap();
    let decoded = PresentMessageResult::decode(&encoded)
        .unwrap()
        .expect("peer send_user returns a PresentMessageResult envelope");
    assert_eq!(decoded.rich_content.fallback_text, "Peer progress update.");

    let stored: Vec<String> = sqlx::query_scalar(
        "SELECT text FROM user_notifications WHERE conversation_id='inbox:writer:op' AND run_id='run-peer-1'",
    )
    .fetch_all(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(stored, vec!["Peer progress update."]);

    let bg_ctx = ToolExecutionContext {
        turn: Turn::Background,
        ..context()
    };
    let err = tool
        .execute_with_context(&bg_ctx, json!({"text": "No"}))
        .await
        .unwrap_err();
    assert_eq!(err.error_code(), "send_user_not_available", "{err}");
}

#[tokio::test]
async fn peer_desktop_progress_send_user_mirrors_to_agent_messages_without_duplicating_final() {
    let pool = test_pool().await;
    sqlx::query("INSERT INTO conversations(id,title,kind,source,created_at,updated_at) VALUES('inbox:writer:op','writer: inbox','agent','inbox','now','now')")
        .execute(&*pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,conversation_id,title,provider,model,created_at,updated_at) VALUES('run-peer-desktop','assistant','running','inbox:writer:op','test','p','m','now','now')")
        .execute(&*pool)
        .await
        .unwrap();

    let tool = SendUserTool::new(pool.clone());
    let peer_ctx = ToolExecutionContext {
        actor_id: "writer".into(),
        conversation_id: Some("inbox:writer:op".into()),
        run_id: Some("run-peer-desktop".into()),
        delegation_depth: 0,
        turn: Turn::Agent,
        desktop_turn: true,
        operator_chat_id: Some("desktop-peer:writer".into()),
        mission_id: Some("mission-1".into()),
        root_run_id: Some("root-run-1".into()),
        ..context()
    };

    tool.execute_with_context(&peer_ctx, json!({"text": "Checking files now"}))
        .await
        .unwrap();
    tool.execute_with_context(&peer_ctx, json!({"text": "All done", "final": true}))
        .await
        .unwrap();

    let notif_texts: Vec<String> = sqlx::query_scalar(
        "SELECT text FROM user_notifications WHERE conversation_id='inbox:writer:op' AND run_id='run-peer-desktop' ORDER BY rowid",
    )
    .fetch_all(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(notif_texts, vec!["Checking files now", "All done"]);

    let mirrored: Vec<(String, String, String, String, String, Option<String>)> = sqlx::query_as(
        "SELECT from_agent, to_agent, content, state, kind, root_chat_conversation_id FROM agent_messages ORDER BY rowid",
    )
    .fetch_all(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(
        mirrored,
        vec![(
            "writer".to_owned(),
            "operator".to_owned(),
            "Checking files now".to_owned(),
            "processed".to_owned(),
            "progress".to_owned(),
            Some("desktop-peer:writer".to_owned()),
        )]
    );
}

#[tokio::test]
async fn send_user_accepts_compact_yaml_ui_and_rejects_invalid_yaml() {
    let pool = test_pool().await;
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,conversation_id,title,provider,model,created_at,updated_at) VALUES('run-ui-yaml','assistant','running','desktop','test','p','m','now','now')")
        .execute(&*pool)
        .await
        .unwrap();

    let tool = SendUserTool::new(pool.clone());
    let ctx = ToolExecutionContext {
        conversation_id: Some("desktop".into()),
        run_id: Some("run-ui-yaml".into()),
        ..context()
    };

    let yaml_ui = r#"
title: Kết quả kiểm tra
state:
  budget: 100
blocks:
  - type: kpi
    label: Ngân sách
    expr: budget * 2
    unit: USD
  - type: button
    label: Áp dụng
    action: Apply 200 USD
"#;
    let encoded = tool
        .execute_with_context(
            &ctx,
            json!({
                "text": "Mình tổng hợp nhanh phương án ngân sách:",
                "ui": yaml_ui,
                "final": true
            }),
        )
        .await
        .expect("send_user with YAML ui should succeed");

    let decoded = PresentMessageResult::decode(&encoded).unwrap().unwrap();
    assert_eq!(
        decoded.rich_content.fallback_text,
        "Mình tổng hợp nhanh phương án ngân sách:"
    );
    assert!(decoded.rich_content.blocks.iter().any(|b| matches!(
        b,
        rushdino_common::rich_content::RichContentBlock::UiWidget { title, .. }
            if title == "Kết quả kiểm tra"
    )));

    let err = tool
        .execute_with_context(
            &ctx,
            json!({
                "text": "Broken UI",
                "ui": "title: Bad\nblocks:\n  - type: nonexistent_widget"
            }),
        )
        .await
        .unwrap_err();
    assert_eq!(err.error_code(), "render_ui_invalid_spec");
}

#[tokio::test]
async fn a_telegram_reply_sends_text_but_no_widget() {
    let pool = test_pool().await;
    let ctx = ToolExecutionContext {
        conversation_id: Some("channel-group".into()),
        ..context()
    };
    sqlx::query("INSERT INTO conversations(id,title,source,created_at,updated_at) VALUES('channel-group','Group','channel','now','now')")
        .execute(&*pool).await.unwrap();
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,conversation_id,title,provider,model,created_at,updated_at) VALUES('run-1','assistant','running','channel-group','test','p','m','now','now')")
        .execute(&*pool).await.unwrap();
    let tool = SendUserTool::new(pool.clone());
    for args in [
        json!({"text": "Plan", "ui": "title: Plan\nblocks:\n  - {type: kpi, label: Seats, value: 12}"}),
        json!({"text": "Plan:\n```ui\ntitle: Plan\nblocks:\n  - {type: divider}\n```"}),
    ] {
        let err = tool.execute_with_context(&ctx, args).await.unwrap_err();
        assert_eq!(err.error_code(), "widgets_not_in_telegram");
    }
    tool.execute_with_context(
        &ctx,
        json!({"text": "Run this:\n```sh\nmake check\n```", "final": true}),
    )
    .await
    .expect("plain text and code still send");
}
