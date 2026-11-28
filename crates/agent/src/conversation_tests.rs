use std::sync::Arc;

use rushdino_common::models::{Message, Role};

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
    let ids = |messages: &[Message]| -> Vec<String> {
        messages.iter().map(|m| m.id.clone()).collect()
    };

    // First use binds the model and returns everything.
    let all = manager
        .context_messages(&conversation.id, "p/a")
        .await
        .unwrap();
    assert_eq!(all.len(), 24);

    // A cursor and summary from compaction: summary pair, then the cursor onward.
    sqlx::query("UPDATE conversations SET context_start_id='m10-0', context_summary='earlier' WHERE id=?")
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
        .list_agent_conversations()
        .await
        .expect("list agent");
    assert_eq!(
        agent.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
        vec!["agent-chat-1"]
    );
}
