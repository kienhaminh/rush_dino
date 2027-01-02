use crate::common::{MockModel, dino, text_chunk};
use rushdino_agent::{react_loop::LoopConfig, session::Session, tool_registry::ToolRegistry};
use rushdino_common::models::Role;
use tokio_util::sync::CancellationToken;

#[tokio::test]
async fn multi_turn_chat_preserves_history_and_keeps_single_system_prompt() {
    let (model, seen) = MockModel::new(vec![text_chunk("Hi there"), text_chunk("Still Dino")]);
    let tools = ToolRegistry::new();
    let mut session = Session::new("s1", &dino());

    let out1 = session
        .send("hello", &model, &tools, &LoopConfig::default(), None, None)
        .await
        .unwrap();
    assert_eq!(out1.response.content, "Hi there");
    assert_eq!(session.history().len(), 2);

    let out2 = session
        .send(
            "who are you?",
            &model,
            &tools,
            &LoopConfig::default(),
            None,
            None,
        )
        .await
        .unwrap();
    assert_eq!(out2.response.content, "Still Dino");
    assert_eq!(session.history().len(), 4);

    let second_req = &seen.lock().unwrap()[1];
    let roles: Vec<&Role> = second_req.messages.iter().map(|m| &m.role).collect();
    assert_eq!(
        roles,
        vec![&Role::System, &Role::User, &Role::Assistant, &Role::User]
    );
    assert_eq!(second_req.messages[0].cache_breakpoint, Some(true));
}

#[tokio::test]
async fn cancelled_turn_leaves_history_untouched() {
    let (model, _) = MockModel::new(vec![text_chunk("First reply")]);
    let tools = ToolRegistry::new();
    let mut session = Session::new("s-cancel", &dino());

    session
        .send("turn 1", &model, &tools, &LoopConfig::default(), None, None)
        .await
        .unwrap();
    assert_eq!(session.history().len(), 2);

    let cancel = CancellationToken::new();
    cancel.cancel();
    let err = session
        .send(
            "turn 2",
            &model,
            &tools,
            &LoopConfig::default(),
            Some(&cancel),
            None,
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("cancelled"));
    assert_eq!(session.history().len(), 2);
}

#[tokio::test]
async fn blank_user_message_is_rejected_without_calling_model() {
    let (model, seen) = MockModel::new(vec![]);
    let tools = ToolRegistry::new();
    let mut session = Session::new("s-blank", &dino());

    let err = session
        .send("   \n ", &model, &tools, &LoopConfig::default(), None, None)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("empty"));
    assert!(seen.lock().unwrap().is_empty());
    assert!(session.history().is_empty());
}
