mod common;

use common::{MockModel, TempDir, dino, text_chunk, tool_chunk};
use rushdino_agent::{
    react_loop::LoopConfig,
    session::{Session, SessionStore},
    tool_registry::ToolRegistry,
    tools::{BasicToolsConfig, basic_registry},
};
use rushdino_common::models::Role;
use serde_json::json;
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
async fn tool_round_commits_user_assistant_tool_and_final_reply() {
    let tmp = TempDir::new("session-tools");
    let registry = basic_registry(BasicToolsConfig::new(&tmp.0));
    let (model, _) = MockModel::new(vec![
        tool_chunk(
            "c1",
            "write_file",
            json!({ "path": "a.txt", "content": "hello" }),
        ),
        text_chunk("Wrote a.txt"),
    ]);
    let mut session = Session::new("s-tools", &dino());

    let out = session
        .send(
            "create a.txt",
            &model,
            &registry,
            &LoopConfig::default(),
            None,
            None,
        )
        .await
        .unwrap();
    assert_eq!(out.response.content, "Wrote a.txt");

    let roles: Vec<&Role> = session.history().iter().map(|m| &m.role).collect();
    assert_eq!(
        roles,
        vec![&Role::User, &Role::Assistant, &Role::Tool, &Role::Assistant]
    );
    assert!(session.history()[1].tool_calls.is_some());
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
async fn store_persists_across_reopen_and_clear_resets_history() {
    let store = SessionStore::connect("sqlite::memory:").await.unwrap();
    let tools = ToolRegistry::new();

    {
        let (model, _) = MockModel::new(vec![text_chunk("Remembered")]);
        let mut session = Session::open("s-store", &dino(), store.clone())
            .await
            .unwrap();
        assert_eq!(session.id(), "s-store");
        assert!(session.history().is_empty());

        session
            .send(
                "my name is Kien",
                &model,
                &tools,
                &LoopConfig::default(),
                None,
                None,
            )
            .await
            .unwrap();
    }

    let (model, seen) = MockModel::new(vec![text_chunk("Your name is Kien")]);
    let mut reopened = Session::open("s-store", &dino(), store.clone())
        .await
        .unwrap();
    assert_eq!(reopened.history().len(), 2);

    reopened
        .send(
            "what is my name?",
            &model,
            &tools,
            &LoopConfig::default(),
            None,
            None,
        )
        .await
        .unwrap();
    assert_eq!(seen.lock().unwrap()[0].messages.len(), 4);
    assert_eq!(reopened.history().len(), 4);

    reopened.clear().await.unwrap();
    assert!(reopened.history().is_empty());

    let after_clear = Session::open("s-store", &dino(), store).await.unwrap();
    assert!(after_clear.history().is_empty());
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
