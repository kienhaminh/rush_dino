use std::{collections::HashSet, sync::Arc};

use super::{admit, boundary};
use crate::conversation::ConversationManager;

async fn seed(pool: &sqlx::SqlitePool, run: &str) {
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,session_id,conversation_id,title,input_text,provider,model,created_at,updated_at) VALUES(?,'assistant','running','desktop','desktop','test','original grant','provider','frozen-model','now','now')")
        .bind(run)
        .execute(pool).await.unwrap();
}

#[tokio::test]
async fn only_writable_direct_operator_runs_admit_steering_and_waits_remain_waits() {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    let manager = ConversationManager::new(pool.clone());
    seed(&pool, "scope").await;
    for (label, change, accepted) in [
        ("running", "UPDATE runtime_runs SET state='running'", true),
        (
            "question",
            "UPDATE runtime_runs SET state='awaiting_input'",
            true,
        ),
        (
            "approval",
            "UPDATE runtime_runs SET state='awaiting_approval'",
            true,
        ),
        ("queued", "UPDATE runtime_runs SET state='queued'", false),
        ("blocked", "UPDATE runtime_runs SET state='blocked'", false),
        (
            "completed",
            "UPDATE runtime_runs SET state='completed'",
            false,
        ),
        ("failed", "UPDATE runtime_runs SET state='failed'", false),
        ("aborted", "UPDATE runtime_runs SET state='aborted'", false),
        (
            "stopping",
            "UPDATE runtime_runs SET abort_requested=1",
            false,
        ),
        (
            "closing",
            "UPDATE runtime_runs SET steering_closed=1",
            false,
        ),
        (
            "delegated",
            "UPDATE runtime_runs SET parent_run_id='scope'",
            false,
        ),
        (
            "background-run",
            "UPDATE runtime_runs SET source='ui_action'",
            false,
        ),
        (
            "background-chat",
            "UPDATE conversations SET source='background' WHERE id='desktop'",
            false,
        ),
        (
            "private",
            "UPDATE conversations SET kind='agent' WHERE id='desktop'",
            false,
        ),
        (
            "other-owner",
            "UPDATE conversations SET owner_id='other' WHERE id='desktop'",
            false,
        ),
        (
            "child-chat",
            "UPDATE conversations SET parent_id='desktop' WHERE id='desktop'",
            false,
        ),
        (
            "archived",
            "UPDATE conversations SET archived_at='now' WHERE id='desktop'",
            false,
        ),
    ] {
        sqlx::query("UPDATE runtime_runs SET state='running',abort_requested=0,steering_closed=0,parent_run_id=NULL,source=NULL")
            .execute(&*pool).await.unwrap();
        sqlx::query("UPDATE conversations SET source='desktop',kind='user',owner_id='local',parent_id=NULL,archived_at=NULL WHERE id='desktop'")
            .execute(&*pool).await.unwrap();
        sqlx::query(change).execute(&*pool).await.unwrap();
        let state_before: String =
            sqlx::query_scalar("SELECT state FROM runtime_runs WHERE id='scope'")
                .fetch_one(&*pool)
                .await
                .unwrap();
        assert_eq!(
            admit(&manager, "scope", label, "new direction, not an Allow")
                .await
                .is_ok(),
            accepted,
            "{label}"
        );
        let state_after: String =
            sqlx::query_scalar("SELECT state FROM runtime_runs WHERE id='scope'")
                .fetch_one(&*pool)
                .await
                .unwrap();
        assert_eq!(
            state_after, state_before,
            "{label}: steering never resolves a wait"
        );
    }
    let model: String = sqlx::query_scalar("SELECT model FROM runtime_runs WHERE id='scope'")
        .fetch_one(&*pool)
        .await
        .unwrap();
    assert_eq!(model, "frozen-model");
}

#[tokio::test]
async fn closing_and_admission_have_one_winner_and_exact_retries_survive_closure() {
    let home = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&home.path().join("race.sqlite"))
            .await
            .unwrap(),
    );
    let manager = ConversationManager::new(pool.clone());
    for index in 0..24 {
        let run = format!("race-{index}");
        seed(&pool, &run).await;
        let seen = HashSet::new();
        let (admitted, closing) = tokio::join!(
            admit(&manager, &run, "request", "accepted input"),
            boundary(&pool, &run, &seen, true),
        );
        let pending = closing.unwrap();
        if admitted.is_ok() {
            assert_eq!(
                pending.len(),
                1,
                "a closing check cannot miss an accepted input"
            );
            let seen = HashSet::from([pending[0].id.as_str()]);
            assert!(boundary(&pool, &run, &seen, true).await.unwrap().is_empty());
            admit(&manager, &run, "request", "accepted input")
                .await
                .unwrap();
            assert!(admit(&manager, &run, "request", "conflicting input")
                .await
                .is_err());
        } else {
            assert!(pending.is_empty());
        }
        assert!(admit(&manager, &run, "new", "too late").await.is_err());
    }
}

#[tokio::test]
async fn enriched_steering_persists_only_explicit_operator_text() {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    let manager = ConversationManager::new(pool.clone());
    seed(&pool, "space").await;
    super::admit_with_source(
        &manager,
        "space",
        "request",
        "[generated header]\nAlways use Korean.",
        Some("Always use Korean."),
    )
    .await
    .unwrap();
    let (content, original): (String, String) = sqlx::query_as(
        "SELECT m.content, o.content FROM run_steering s JOIN messages m ON m.id=s.message_id JOIN operator_message_sources o ON o.message_id=m.id WHERE s.run_id='space'",
    ).fetch_one(pool.as_ref()).await.unwrap();
    assert_eq!(content, "[generated header]\nAlways use Korean.");
    assert_eq!(original, "Always use Korean.");
    assert!(
        super::admit_with_source(&manager, "space", "bad", "[header] hello", Some("invented"))
            .await
            .is_err()
    );
}
