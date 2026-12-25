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
    let main_id = rushdino_common::bot_identity::main_id(&pool).await.unwrap();
    let tool = FollowUpTool(pool);
    let ctx = ToolExecutionContext {
        actor_id: main_id,
        actor_is_main: true,
        turn: TurnAuthority::Main,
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

#[tokio::test]
async fn peer_follow_up_requires_direct_desktop_origin_and_cannot_change_global_setting() {
    use crate::agent_message_store::{insert_structured, SendMessageOptions};
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    sqlx::query("INSERT INTO bots(id,slug) VALUES('11111111-1111-4111-8111-111111111111','peer')")
        .execute(&pool)
        .await
        .unwrap();
    let mut conn = pool.acquire().await.unwrap();
    insert_structured(
        &mut conn,
        SendMessageOptions {
            id: Some("request".into()),
            from: "operator".into(),
            to: "11111111-1111-4111-8111-111111111111".into(),
            content: "Check this task".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    drop(conn);
    let tool = FollowUpTool(pool.clone());
    let mut ctx = ToolExecutionContext {
        actor_id: "11111111-1111-4111-8111-111111111111".into(),
        turn: TurnAuthority::Agent,
        desktop_turn: true,
        conversation_id: Some("inbox-11111111-1111-4111-8111-111111111111".into()),
        ..Default::default()
    };
    ctx.operator_messages
        .write()
        .unwrap()
        .push(OperatorMessage {
            id: "request".into(),
            conversation_id: "desktop-peer:11111111-1111-4111-8111-111111111111".into(),
            said_at: Utc::now(),
            text: "Check this task".into(),
        });
    assert!(tool.offered(&ctx));
    assert!(tool
        .call(
            &ctx,
            serde_json::from_value(json!({"action":"list"})).unwrap()
        )
        .await
        .is_ok());
    assert!(matches!(
        tool.call(
            &ctx,
            serde_json::from_value(json!({"action":"disable"})).unwrap()
        )
        .await,
        Err(AppError::Validation(_))
    ));
    ctx.desktop_turn = false;
    assert!(!tool.offered(&ctx));
    assert!(tool
        .call(
            &ctx,
            serde_json::from_value(json!({"action":"list"})).unwrap()
        )
        .await
        .is_err());
    ctx.desktop_turn = true;
    ctx.space_binding = crate::space_binding::SpaceBinding::legacy_pinned("m-follow", "/tmp/space");
    assert!(!tool.offered(&ctx));
    ctx.space_binding = crate::space_binding::SpaceBinding::None;
    sqlx::query("UPDATE bot_messages SET loop_id='routine' WHERE id='request'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(tool
        .call(
            &ctx,
            serde_json::from_value(json!({"action":"list"})).unwrap()
        )
        .await
        .is_err());
}
