use crate::common::{MockModel, TempDir, dino, text_chunk, tool_chunk};
use rushdino_agent::{
    react_loop::LoopConfig,
    session::{Session, SessionStore},
    tool_registry::ToolRegistry,
    tools::{BasicToolsConfig, basic_registry},
};
use rushdino_common::models::Role;
use serde_json::json;

#[tokio::test]
async fn persists_messages_and_tool_calls_across_reopen() {
    let tmp = TempDir::new("sqlite-tools");
    let store = SessionStore::connect("sqlite::memory:").await.unwrap();
    let tools = basic_registry(BasicToolsConfig::new(&tmp.0));

    {
        let (model, _) = MockModel::new(vec![
            tool_chunk(
                "c1",
                "write_file",
                json!({"path": "hi.txt", "content": "ok"}),
            ),
            text_chunk("Saved hi.txt"),
        ]);
        let mut session = Session::open("chat-1", &dino(), store.clone())
            .await
            .unwrap();
        assert_eq!(session.id(), "chat-1");
        assert!(session.history().is_empty());
        session
            .send(
                "save hi.txt",
                &model,
                &tools,
                &LoopConfig::default(),
                None,
                None,
            )
            .await
            .unwrap();
    }

    let (model, seen) = MockModel::new(vec![text_chunk("Follow-up after reopen")]);
    let mut reopened = Session::open("chat-1", &dino(), store.clone())
        .await
        .unwrap();
    assert_eq!(reopened.history().len(), 4);
    assert_eq!(reopened.history()[0].role, Role::User);
    assert_eq!(reopened.history()[1].role, Role::Assistant);
    assert_eq!(
        reopened.history()[1].tool_calls.as_ref().unwrap()[0].name,
        "write_file"
    );
    assert_eq!(reopened.history()[2].role, Role::Tool);
    assert_eq!(reopened.history()[3].content, "Saved hi.txt");

    // Reopened session sends restored history to the model on the next turn.
    reopened
        .send(
            "what did you save?",
            &model,
            &tools,
            &LoopConfig::default(),
            None,
            None,
        )
        .await
        .unwrap();
    assert_eq!(seen.lock().unwrap()[0].messages.len(), 6); // System + 4 restored + 1 new User
    assert_eq!(reopened.history().len(), 6);
}

#[tokio::test]
async fn session_store_lists_titles_and_clears_sessions() {
    let store = SessionStore::connect("sqlite::memory:").await.unwrap();
    let tools = ToolRegistry::new();
    let (model, _) = MockModel::new(vec![text_chunk("a"), text_chunk("b")]);

    let mut s1 = Session::open("s1", &dino(), store.clone()).await.unwrap();
    s1.send("first", &model, &tools, &LoopConfig::default(), None, None)
        .await
        .unwrap();
    store.set_title("s1", "First chat").await.unwrap();

    let mut s2 = Session::open("s2", &dino(), store.clone()).await.unwrap();
    s2.send("second", &model, &tools, &LoopConfig::default(), None, None)
        .await
        .unwrap();
    store.set_title("s2", "Second chat").await.unwrap();

    let listed = store.list_sessions().await.unwrap();
    assert_eq!(listed.len(), 2);
    assert!(
        listed
            .iter()
            .any(|s| s.id == "s1" && s.title == "First chat")
    );
    assert!(
        listed
            .iter()
            .any(|s| s.id == "s2" && s.title == "Second chat")
    );

    s1.clear().await.unwrap();
    assert!(s1.history().is_empty());
    let after_clear = Session::open("s1", &dino(), store.clone()).await.unwrap();
    assert!(after_clear.history().is_empty());

    let remaining = store.list_sessions().await.unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, "s2");
    assert!(
        store
            .load_full_history("s1", None, 50)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn links_bot_id_tracks_latest_seq_and_loads_window_around_seq() {
    let store = SessionStore::connect("sqlite::memory:").await.unwrap();
    store
        .ensure_bot_session("bot:coder", "coder", "Coder")
        .await
        .unwrap();

    let listed = store.list_sessions().await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, "bot:coder");
    assert_eq!(listed[0].bot_id, "coder");
    assert_eq!(store.latest_seq("bot:coder").await.unwrap(), None);

    let msgs: Vec<rushdino_common::models::Message> = (1..=10)
        .map(|i| {
            rushdino_common::models::Message::new(format!("m{i}"), Role::User, format!("msg {i}"))
        })
        .collect();
    store.append("bot:coder", &msgs).await.unwrap();

    let latest = store.latest_seq("bot:coder").await.unwrap().unwrap();
    assert_eq!(latest, 10);

    let around = store
        .load_messages_around("bot:coder", 5, 2, 2)
        .await
        .unwrap();
    let contents: Vec<&str> = around.iter().map(|m| m.message.content.as_str()).collect();
    assert_eq!(contents, vec!["msg 3", "msg 4", "msg 5", "msg 6", "msg 7"]);
}
