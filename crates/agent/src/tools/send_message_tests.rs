use super::SendUserTool;
use crate::{
    caller::Turn, engine::present_message::PresentMessageResult,
    runtime_context::ToolExecutionContext, tool_registry::Tool,
};
use serde_json::json;
use std::sync::Arc;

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
    let pool = sqlx::SqlitePool::connect(":memory:").await.unwrap();
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    let pool = Arc::new(pool);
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
    let pool = Arc::new(sqlx::SqlitePool::connect(":memory:").await.unwrap());
    rushdino_common::db::run_migrations(&pool).await.unwrap();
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
    let pool = sqlx::SqlitePool::connect(":memory:").await.unwrap();
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    let pool = Arc::new(pool);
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
