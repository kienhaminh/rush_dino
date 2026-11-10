use super::{SendMessageTool, SendUserTool};
use crate::{
    caller::{PermissionPolicy, Turn},
    system_broker::{
        InputRequest, InputRequestResult, ShellExecRequest, ShellExecResult, SystemBroker,
        UserMessageRequest,
    },
    tool_registry::Tool,
    tools::{
        bash::{with_tool_execution_context, ToolExecutionContext},
        present_message::PresentMessageResult,
    },
};
use async_trait::async_trait;
use rushdino_common::{AppError, Result};
use serde_json::json;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Broker(Mutex<Vec<UserMessageRequest>>);
#[async_trait]
impl SystemBroker for Broker {
    async fn execute_shell(&self, _: ShellExecRequest) -> Result<ShellExecResult> {
        Err(AppError::Agent("unexpected shell".into()))
    }
    async fn request_user_input(&self, _: InputRequest) -> Result<InputRequestResult> {
        Err(AppError::Agent("unexpected input".into()))
    }
    async fn send_user_message(&self, request: UserMessageRequest) -> Result<String> {
        self.0.lock().unwrap().push(request);
        Ok("message-1".into())
    }
}
fn context() -> ToolExecutionContext {
    ToolExecutionContext {
        actor_id: "main".into(),
        session_id: None,
        conversation_id: Some("chat-1".into()),
        run_id: Some("run-1".into()),
        delegation_depth: 0,
        workspace_override: None,
        root_run_id: None,
        root_chat: None,
        parent_context: None,
        ws_event_tx: None,
        turn: Turn::Main,
        permission_policy: PermissionPolicy::default(),
        permission_task: None,
    }
}
#[tokio::test]
async fn send_uses_execution_context_and_rejects_invalid_requests() {
    let broker = Arc::new(Broker::default());
    let tool = SendMessageTool::new(broker.clone());
    let output = with_tool_execution_context(
        context(),
        tool.execute(json!({"text":"  Progress made.  "})),
    )
    .await
    .unwrap();
    assert!(output.contains("message-1"));
    assert_eq!(
        *broker.0.lock().unwrap(),
        vec![UserMessageRequest {
            conversation_id: "chat-1".into(),
            run_id: "run-1".into(),
            text: "Progress made.".into()
        }]
    );
    for args in [
        json!({"text":" "}),
        json!({"text":"x".repeat(2001)}),
        json!({"text":"ok", "conversation_id":"other"}),
    ] {
        assert!(with_tool_execution_context(context(), tool.execute(args))
            .await
            .is_err());
    }
    for ctx in [
        ToolExecutionContext {
            actor_id: "other".into(),
            ..context()
        },
        ToolExecutionContext {
            delegation_depth: 1,
            ..context()
        },
        ToolExecutionContext {
            turn: Turn::Agent,
            ..context()
        },
        ToolExecutionContext {
            run_id: None,
            ..context()
        },
        ToolExecutionContext {
            conversation_id: None,
            ..context()
        },
    ] {
        assert!(
            with_tool_execution_context(ctx, tool.execute(json!({"text":"ok"})))
                .await
                .is_err()
        );
    }
    assert_eq!(broker.0.lock().unwrap().len(), 1);
    assert_eq!(tool.max_calls_per_turn(), Some(3));
}

#[tokio::test]
async fn send_user_records_notification_and_returns_presentation_envelope() {
    let pool = sqlx::SqlitePool::connect(":memory:").await.unwrap();
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    let pool = Arc::new(pool);

    let broker = Arc::new(Broker::default());
    let tool = SendUserTool::with_pool(broker.clone(), pool.clone());
    let ctx = ToolExecutionContext {
        conversation_id: Some("desktop".into()),
        run_id: Some("run-desktop-1".into()),
        ..context()
    };
    let encoded = with_tool_execution_context(
        ctx,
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
    assert!(broker.0.lock().unwrap().is_empty());
}
