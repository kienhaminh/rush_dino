use super::*;
use crate::runtime_context::ToolExecutionContext;

#[tokio::test]
async fn mutations_fail_closed_without_an_intent_provider() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    sqlx::query(
        "INSERT INTO conversations(id,title,source,created_at,updated_at)
        VALUES('chat','Chat','desktop',CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",
    )
    .execute(&pool)
    .await
    .unwrap();
    let tool = FollowUpTool(pool);
    let ctx = ToolExecutionContext {
        actor_id: "main".into(),
        turn: Turn::Main,
        conversation_id: Some("chat".into()),
        ..Default::default()
    };
    ctx.operator_messages
        .write()
        .unwrap()
        .push(OperatorMessage {
            id: "latest".into(),
            conversation_id: "chat".into(),
            said_at: Utc::now(),
            text: "Please check this task in two hours if it is unassigned".into(),
        });
    for args in [
        json!({"action":"create","task_id":"task","request":"Please","notify_when":"unassigned","after_seconds":7200}),
        json!({"action":"cancel","goal_id":"goal"}),
        json!({"action":"disable"}),
    ] {
        let parsed: FollowUpArgs = serde_json::from_value(args).unwrap();
        assert!(matches!(
            tool.call(&ctx, parsed).await,
            Err(AppError::Provider(_))
        ));
    }
    assert_eq!(
        tool.action_scope(&json!({"action":"disable"})),
        ActionScope::Workspace
    );
    assert_eq!(
        tool.action_scope(&json!({"action":"enable"})),
        ActionScope::Workspace
    );
    assert_eq!(
        tool.action_scope(&json!({"action":"cancel"})),
        ActionScope::Conversation
    );
}

#[test]
fn isolated_classifier_only_allows_cli_adapters_with_no_tool_enforcement() {
    use rushdino_providers::{types::CliBackendKind, CliHeadlessProvider, Provider};
    for (backend, expected) in [
        (CliBackendKind::Claude, true),
        (CliBackendKind::Antigravity, true),
        (CliBackendKind::Codex, false),
        (CliBackendKind::OpenCode, false),
    ] {
        let provider = Provider::CliHeadless(CliHeadlessProvider::new(
            backend,
            Default::default(),
            Default::default(),
            "model".into(),
        ));
        assert_eq!(provider.supports_isolated_no_tools(), expected);
    }
}
