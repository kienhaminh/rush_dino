use std::sync::Arc;

use rushdino_common::models::{Message, Role};
use sqlx::SqlitePool;
use uuid::Uuid;

use crate::conversation::ConversationManager;
use crate::conversation_completion::{TranscriptPolicy, TurnCompletion};

async fn manager() -> ConversationManager {
    let pool = SqlitePool::connect(":memory:").await.expect("memory db");
    rushdino_common::db::run_migrations(&pool)
        .await
        .expect("run migrations");
    ConversationManager::new(Arc::new(pool))
}

/// Completes a turn that compacted its history and returns the stored
/// `context_summary`.
async fn compacted_turn(
    manager: &ConversationManager,
    id: &str,
    opening_ids: &[String],
) -> Option<String> {
    let [summary, ack] = crate::compaction::summary_pair("summary of the old turn");
    let reply = Message::new(Uuid::new_v4().to_string(), Role::Assistant, "reply");
    let messages = [summary, ack, reply];
    let stored = manager
        .complete_turn(
            id,
            TurnCompletion {
                opening_ids,
                messages: &messages,
                transcript: TranscriptPolicy::Preserve {
                    suppressed_reply: None,
                },
            },
            async { Ok(None) },
        )
        .await
        .expect("complete turn");
    assert_eq!(stored.len(), 1, "the reply is kept");
    sqlx::query_scalar("SELECT context_summary FROM conversations WHERE id=?")
        .bind(id)
        .fetch_one(manager.pool().as_ref())
        .await
        .expect("read summary")
}

#[tokio::test]
async fn a_turn_finishing_after_a_reset_keeps_its_summary_out() {
    let manager = manager().await;
    let mut summaries = Vec::new();
    for reset in [false, true] {
        let id = format!("conv-{reset}");
        manager
            .create_conversation_with_id(&id, "Example")
            .await
            .expect("create conversation");
        let old = Message::new(Uuid::new_v4().to_string(), Role::User, "old turn");
        manager.save_message(&id, &old).await.expect("save message");
        if reset {
            manager.reset_conversation(&id).await.expect("reset");
        }
        summaries.push(compacted_turn(&manager, &id, std::slice::from_ref(&old.id)).await);
    }
    assert_eq!(
        summaries,
        vec![Some("summary of the old turn".to_owned()), None]
    );
}

#[tokio::test]
async fn a_long_transcript_still_finds_its_opening_messages() {
    let manager = manager().await;
    manager
        .create_conversation_with_id("long", "Long")
        .await
        .expect("create conversation");
    let old = Message::new(Uuid::new_v4().to_string(), Role::User, "old turn");
    manager
        .save_message("long", &old)
        .await
        .expect("save message");
    // More ids than SQLite takes bound parameters.
    let mut opening: Vec<String> = (0..40_000).map(|n| format!("gone-{n}")).collect();
    opening.push(old.id);
    assert_eq!(
        compacted_turn(&manager, "long", &opening).await.as_deref(),
        Some("summary of the old turn")
    );
}
