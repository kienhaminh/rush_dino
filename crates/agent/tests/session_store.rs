mod common;

use common::{MockModel, TempDir, dino, text_chunk, tool_chunk};
use rushdino_agent::{
    react_loop::LoopConfig,
    session::{CompactionConfig, Session, SessionStore},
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

    let reopened = Session::open("chat-1", &dino(), store.clone())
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
}

#[tokio::test]
async fn compaction_keeps_full_paginated_history_and_loads_trimmed_context() {
    let store = SessionStore::connect("sqlite::memory:").await.unwrap();
    let tools = ToolRegistry::new();
    let (model, _) = MockModel::new(vec![
        text_chunk("Answer 1"),
        text_chunk("Answer 2"),
        text_chunk("Answer 3"),
        text_chunk("Compact summary of turns 1 and 2"),
    ]);

    let mut session = Session::open("chat-compact", &dino(), store.clone())
        .await
        .unwrap();
    for msg in ["Question 1", "Question 2", "Question 3"] {
        session
            .send(msg, &model, &tools, &LoopConfig::default(), None, None)
            .await
            .unwrap();
    }

    let compacted = session
        .compact(
            &model,
            &CompactionConfig {
                max_tokens: 1,
                keep_recent: 2,
                model: None,
                ..CompactionConfig::default()
            },
        )
        .await
        .unwrap();
    assert!(compacted);

    // Reopening for model context returns only the summary + last 2 messages.
    let loaded = store.load("chat-compact").await.unwrap();
    assert_eq!(
        loaded.compaction.as_ref().unwrap().summary,
        "Compact summary of turns 1 and 2"
    );
    assert_eq!(loaded.messages.len(), 2);
    assert_eq!(loaded.messages[0].content, "Question 3");

    // Multi-device UI pagination still sees all 6 original messages in order.
    let page2 = store
        .load_full_history("chat-compact", None, 3)
        .await
        .unwrap();
    assert_eq!(page2.len(), 3);
    assert_eq!(page2[0].message.content, "Answer 2");
    assert_eq!(page2[2].message.content, "Answer 3");

    let page1 = store
        .load_full_history("chat-compact", Some(page2[0].seq), 10)
        .await
        .unwrap();
    assert_eq!(page1.len(), 3);
    assert_eq!(page1[0].message.content, "Question 1");
    assert_eq!(page1[2].message.content, "Question 2");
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
async fn file_backed_sqlite_survives_reconnect() {
    let tmp = TempDir::new("sqlite-disk");
    let db_path = tmp.0.join("sessions.db");
    let url = format!("sqlite://{}", db_path.display());
    let tools = ToolRegistry::new();

    {
        let store = SessionStore::connect(&url).await.unwrap();
        let (model, _) = MockModel::new(vec![text_chunk("Persisted on disk")]);
        let mut session = Session::open("disk-1", &dino(), store).await.unwrap();
        session
            .send(
                "remember this",
                &model,
                &tools,
                &LoopConfig::default(),
                None,
                None,
            )
            .await
            .unwrap();
    }

    let store2 = SessionStore::connect(&url).await.unwrap();
    let reopened = Session::open("disk-1", &dino(), store2).await.unwrap();
    assert_eq!(reopened.history().len(), 2);
    assert_eq!(reopened.history()[0].content, "remember this");
    assert_eq!(reopened.history()[1].content, "Persisted on disk");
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
