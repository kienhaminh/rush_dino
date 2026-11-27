use super::SendUserTool;
use crate::{
    caller::{PermissionPolicy, Turn},
    tool_registry::Tool,
    tools::{
        bash::{with_tool_execution_context, ToolExecutionContext},
        present_message::PresentMessageResult,
    },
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
        permission_policy: PermissionPolicy::default(),
        permission_task: None,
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
    let encoded = with_tool_execution_context(
        ctx.clone(),
        tool.execute(json!({"text": "  Đã kiểm tra xong cấu hình.  "})),
    )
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
    assert!(
        with_tool_execution_context(ctx, tool.execute(json!({"text":"too late"})))
            .await
            .is_err()
    );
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
