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
                notification_run: None,
                run_output: None,
                opening_ids,
                messages: &messages,
                transcript: TranscriptPolicy::Preserve,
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

#[tokio::test]
async fn completion_links_matching_progress_atomically_without_trace() {
    let manager = manager().await;
    let pool = manager.pool();
    for rollback in [false, true] {
        let id = format!("progress-{rollback}");
        let run = format!("run-{rollback}");
        manager
            .create_conversation_with_id(&id, "Example")
            .await
            .unwrap();
        let mut connection = pool.acquire().await.unwrap();
        let notification = rushdino_common::user_notifications::publish_progress(
            &mut connection,
            &id,
            &run,
            "Done.",
        )
        .await
        .unwrap();
        drop(connection);
        if rollback {
            sqlx::query("CREATE TRIGGER reject_completion BEFORE UPDATE ON conversations BEGIN SELECT RAISE(ABORT, 'rejected'); END")
                .execute(pool.as_ref()).await.unwrap();
        }
        let final_message = Message::new(format!("final-{rollback}"), Role::Assistant, "  Done.  ");
        assert!(final_message.trace_id.is_none());
        let result = manager
            .complete_turn(
                &id,
                TurnCompletion {
                    opening_ids: &[],
                    messages: std::slice::from_ref(&final_message),
                    transcript: TranscriptPolicy::Preserve,
                    notification_run: Some(&run),
                    run_output: None,
                },
                async { Ok(None) },
            )
            .await;
        assert_eq!(result.is_err(), rollback);
        let linked: Option<String> =
            sqlx::query_scalar("SELECT final_message_id FROM user_notifications WHERE id=?")
                .bind(&notification)
                .fetch_one(pool.as_ref())
                .await
                .unwrap();
        assert_eq!(
            linked.as_deref(),
            (!rollback).then_some(final_message.id.as_str())
        );
        let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM messages WHERE id=?)")
            .bind(&final_message.id)
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
        assert_eq!(exists, !rollback);
        if rollback {
            sqlx::query("DROP TRIGGER reject_completion")
                .execute(pool.as_ref())
                .await
                .unwrap();
        }
    }
}

#[tokio::test]
async fn completion_serializes_publication_against_stop_even_after_the_final_model_check() {
    let manager = manager().await;
    let pool = manager.pool();
    let runtime = crate::runtime::AgentRuntime::new(pool.clone());
    for abort_first in [true, false] {
        let run = format!("commit-race-{abort_first}");
        sqlx::query("INSERT INTO runtime_runs(id,kind,state,conversation_id,title,provider,model,created_at,updated_at) VALUES(?,'assistant','running','desktop','test','p','m','now','now')")
            .bind(&run).execute(&*pool).await.unwrap();
        let [summary, ack] = crate::compaction::summary_pair("compacted history");
        let reply = Message::new(
            format!("reply-{abort_first}"),
            Role::Assistant,
            "final fallback",
        );
        let messages = [summary, ack, reply];
        let result = manager
            .complete_turn(
                "desktop",
                TurnCompletion {
                    notification_run: Some(&run),
                    run_output: Some("final fallback"),
                    opening_ids: &[],
                    messages: &messages,
                    transcript: TranscriptPolicy::Preserve,
                },
                async {
                    // Prompt refresh is after the model has returned, before the publication transaction.
                    if abort_first {
                        runtime.abort_run(&run).await.unwrap();
                    }
                    Ok(None)
                },
            )
            .await;
        assert_eq!(result.is_err(), abort_first);
        let stopped = runtime.abort_run(&run).await.unwrap().snapshot;
        assert_eq!(
            stopped.state,
            if abort_first {
                crate::RunState::Aborted
            } else {
                crate::RunState::Completed
            }
        );
        let present: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM messages WHERE id=?)")
            .bind(&messages[2].id)
            .fetch_one(&*pool)
            .await
            .unwrap();
        assert_eq!(
            present, !abort_first,
            "the transaction winner owns publication"
        );
    }
}
