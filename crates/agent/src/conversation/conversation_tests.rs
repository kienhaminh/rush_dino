use std::sync::Arc;

use rushdino_common::models::{ConversationKind, Message, Role};

use super::*;

#[tokio::test]
async fn context_starts_at_its_cursor_and_a_model_switch_keeps_eight_user_turns() {
    let manager = setup_manager().await;
    let conversation = manager
        .create_conversation_with_id("conv-context", "Context")
        .await
        .expect("create conversation");
    let start = chrono::Utc::now() - chrono::Duration::seconds(100);
    for turn in 0..12 {
        for (offset, role) in [(0, Role::User), (1, Role::Assistant)] {
            let mut message =
                Message::new(format!("m{turn:02}-{offset}"), role, format!("turn {turn}"));
            message.created_at = start + chrono::Duration::seconds(turn * 2 + offset);
            manager
                .save_message(&conversation.id, &message)
                .await
                .expect("save");
        }
    }
    let ids =
        |messages: &[Message]| -> Vec<String> { messages.iter().map(|m| m.id.clone()).collect() };

    // First use binds the model and returns everything.
    let all = manager
        .context_messages(&conversation.id, "p/a")
        .await
        .unwrap();
    assert_eq!(all.len(), 24);

    // A cursor and summary from compaction: summary pair, then the cursor onward.
    sqlx::query(
        "UPDATE conversations SET context_start_id='m10-0', context_summary='earlier' WHERE id=?",
    )
    .bind(&conversation.id)
    .execute(manager.pool.as_ref())
    .await
    .unwrap();
    let compacted = manager
        .context_messages(&conversation.id, "p/a")
        .await
        .unwrap();
    assert_eq!(compacted.len(), 2 + 4);
    assert!(compacted[0].content.contains("earlier"));
    assert_eq!(ids(&compacted[2..]), ["m10-0", "m10-1", "m11-0", "m11-1"]);

    // Decision evidence is read-only, and an automatic switch keeps the summary/cursor.
    let snapshot = manager
        .context_snapshot(&conversation.id, None)
        .await
        .unwrap();
    assert!(snapshot[0].content.contains("earlier"));
    let automatic = manager
        .context_messages_with_policy(&conversation.id, "p/auto", true)
        .await
        .unwrap();
    assert_eq!(automatic.len(), 6);
    assert!(automatic[0].content.contains("earlier"));
    assert_eq!(ids(&automatic[2..]), ["m10-0", "m10-1", "m11-0", "m11-1"]);
    manager
        .context_messages_with_policy(&conversation.id, "p/a", true)
        .await
        .unwrap();

    // A missing cursor message falls back to the whole history without the summary.
    sqlx::query("UPDATE conversations SET context_start_id='gone' WHERE id=?")
        .bind(&conversation.id)
        .execute(manager.pool.as_ref())
        .await
        .unwrap();
    assert_eq!(
        manager
            .context_messages(&conversation.id, "p/a")
            .await
            .unwrap()
            .len(),
        24
    );

    // Switching models keeps the last eight user turns and drops the summary.
    let switched = manager
        .context_messages(&conversation.id, "p/b")
        .await
        .unwrap();
    assert_eq!(switched.first().unwrap().id, "m04-0");
    assert_eq!(switched.len(), 16);
}

async fn setup_manager() -> ConversationManager {
    let pool = SqlitePool::connect(":memory:").await.expect("memory db");
    rushdino_common::db::run_migrations(&pool)
        .await
        .expect("run migrations");
    ConversationManager::new(Arc::new(pool))
}

#[tokio::test]
async fn reset_preserves_conversation_record() {
    let manager = setup_manager().await;
    let conversation = manager
        .create_conversation_with_id("conv-example", "Example")
        .await
        .expect("create conversation");
    manager
        .save_message(
            &conversation.id,
            &Message {
                tool_image: None,
                attachments: Vec::new(),
                id: Uuid::new_v4().to_string(),
                role: Role::User,
                content: "hello".to_owned(),
                tool_calls: None,
                rich_content: None,
                thinking: None,
                anthropic_content: None,
                trace_id: None,
                cache_breakpoint: None,
                is_ephemeral: None,
                system_layers: None,
                created_at: Utc::now(),
            },
        )
        .await
        .expect("save message");

    let pool = manager.pool();
    let mut connection = pool.acquire().await.unwrap();
    rushdino_common::user_notifications::publish_progress(
        &mut connection,
        &conversation.id,
        "run-1",
        "working",
    )
    .await
    .unwrap();
    drop(connection);
    manager
        .reset_conversation(&conversation.id)
        .await
        .expect("reset conversation");
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM user_notifications WHERE conversation_id=?")
            .bind(&conversation.id)
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    assert_eq!(count, 0);
    let messages = manager
        .get_messages(&conversation.id)
        .await
        .expect("read messages after reset");
    assert!(messages.is_empty());

    let record = manager
        .get_conversation_record(&conversation.id)
        .await
        .expect("record survives reset");
    assert_eq!(record.conversation.id, conversation.id);
}

#[tokio::test]
async fn user_and_agent_conversations_use_explicit_kinds() {
    let manager = setup_manager().await;
    manager
        .create_user_conversation_with_id("desktop-extra", "Desktop extra", "local", "desktop")
        .await
        .expect("create explicit user conversation");
    manager
        .create_agent_conversation_with_id("agent-chat-1", "Agent chat")
        .await
        .expect("create explicit agent conversation");

    let user = manager.list_conversations().await.expect("list user");
    let user_ids: Vec<&str> = user.iter().map(|c| c.id.as_str()).collect();
    assert!(user_ids.contains(&"desktop"));
    assert!(user_ids.contains(&"desktop-extra"));
    assert_eq!(user.len(), 2);
    let agent = manager
        .get_conversation("agent-chat-1")
        .await
        .expect("get agent");
    assert_eq!(agent.kind, ConversationKind::Agent);
}

#[tokio::test]
async fn compacted_summary_prefix_stays_byte_identical_across_turns() {
    let manager = setup_manager().await;
    let conversation = manager
        .create_conversation_with_id("conv-compact-cache", "Compact Cache")
        .await
        .expect("create conversation");
    let t0 = chrono::DateTime::parse_from_rfc3339("2026-06-01T10:00:00Z")
        .unwrap()
        .with_timezone(&Utc);
    for (idx, (role, text)) in [
        (Role::User, "first question"),
        (Role::Assistant, "first answer"),
        (Role::User, "second question"),
        (Role::Assistant, "second answer"),
    ]
    .into_iter()
    .enumerate()
    {
        let mut msg = Message::new(format!("msg-{idx}"), role, text);
        msg.created_at = t0 + chrono::Duration::seconds(idx as i64);
        manager
            .save_message(&conversation.id, &msg)
            .await
            .expect("save message");
    }
    manager
        .persist_context_compaction(&conversation.id, "p/a", "msg-2", "earlier summary", None)
        .await
        .expect("persist compaction");

    let turn_1 = manager
        .context_messages(&conversation.id, "p/a")
        .await
        .expect("turn 1 context");
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    let turn_2 = manager
        .context_messages(&conversation.id, "p/a")
        .await
        .expect("turn 2 context");

    assert_eq!(turn_1[0].created_at, turn_2[0].created_at);
    assert_eq!(turn_1[1].created_at, turn_2[1].created_at);
    assert_eq!(turn_1[0].content, turn_2[0].content);

    let mut req_1 = rushdino_providers::types::ChatRequest {
        messages: turn_1,
        ..Default::default()
    };
    let mut req_2 = rushdino_providers::types::ChatRequest {
        messages: turn_2,
        ..Default::default()
    };
    crate::prompt_cache::prepare_chat_request(&mut req_1, None);
    crate::prompt_cache::prepare_chat_request(&mut req_2, None);

    assert!(!req_1.messages[0].content.starts_with("[sent "));
    assert_eq!(req_1.messages[0].content, req_2.messages[0].content);
    assert_eq!(req_1.messages[1].content, req_2.messages[1].content);
    assert_eq!(req_1.messages[2].content, req_2.messages[2].content);
}
