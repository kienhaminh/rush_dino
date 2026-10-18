use std::sync::Arc;

use sqlx::sqlite::SqlitePoolOptions;

use rushdino_common::db::run_migrations;

use super::*;
use crate::InputRequestStatus;

async fn create_runtime() -> AgentRuntime {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("connect runtime test sqlite");
    run_migrations(&pool).await.expect("run migrations");
    AgentRuntime::new(Arc::new(pool))
}

#[tokio::test]
async fn assistant_runs_queue_fifo_and_renumber_after_abort() {
    let runtime = create_runtime().await;

    let (first, first_started) = runtime
        .submit_assistant_run("session-1", "conv-1", "First", "one", "openai", "gpt-5")
        .await
        .expect("submit first run");
    let (second, second_started) = runtime
        .submit_assistant_run("session-1", "conv-1", "Second", "two", "openai", "gpt-5")
        .await
        .expect("submit second run");
    let (third, third_started) = runtime
        .submit_assistant_run("session-1", "conv-1", "Third", "three", "openai", "gpt-5")
        .await
        .expect("submit third run");

    assert!(first_started);
    assert!(!second_started);
    assert!(!third_started);
    assert_eq!(first.state, RunState::Running);
    assert_eq!(second.state, RunState::Queued);
    assert_eq!(second.queue_position, Some(1));
    assert_eq!(third.queue_position, Some(2));

    let aborted = runtime
        .abort_run(&second.id)
        .await
        .expect("abort queued run");
    assert!(aborted.removed_from_queue);
    assert_eq!(aborted.snapshot.state, RunState::Aborted);

    let renumbered = runtime.get_run(&third.id).await.expect("reload third");
    assert_eq!(renumbered.queue_position, Some(1));

    runtime
        .mark_completed(&first.id, "first finished")
        .await
        .expect("complete first");
    let next_run = runtime
        .finish_assistant_run(&first.id)
        .await
        .expect("advance queue");

    assert_eq!(next_run.as_deref(), Some(third.id.as_str()));
    let promoted = runtime
        .get_run(&third.id)
        .await
        .expect("reload promoted run");
    assert_eq!(promoted.state, RunState::Running);
    assert_eq!(promoted.queue_position, None);
}

#[tokio::test]
async fn input_request_transitions_resume_running_and_abort_cleanly() {
    let runtime = create_runtime().await;
    let (run, _) = runtime
        .submit_assistant_run("session-4", "conv-4", "Input", "body", "openai", "gpt-5")
        .await
        .expect("submit run");

    let awaiting = runtime
        .mark_awaiting_input(&run.id, "request_user_input")
        .await
        .expect("mark awaiting input");
    assert_eq!(awaiting.state, RunState::AwaitingInput);

    let resumed = runtime
        .record_input_resolution(&run.id, InputRequestStatus::Submitted)
        .await
        .expect("resume after input");
    assert_eq!(resumed.state, RunState::Running);

    runtime
        .mark_awaiting_input(&run.id, "request_user_input")
        .await
        .expect("mark awaiting input again");
    let aborted = runtime.abort_run(&run.id).await.expect("abort waiting run");
    assert_eq!(aborted.snapshot.state, RunState::Aborted);

    let resolved_after_abort = runtime
        .record_input_resolution(&run.id, InputRequestStatus::Cancelled)
        .await
        .expect("resolution after abort should preserve aborted state");
    assert_eq!(resolved_after_abort.state, RunState::Aborted);
}

#[tokio::test]
async fn runs_from_different_sessions_on_one_conversation_are_serialized() {
    let runtime = create_runtime().await;

    let (desktop, desktop_started) = runtime
        .submit_assistant_run("ws-desktop", "main", "Desktop", "hi", "openai", "gpt-5")
        .await
        .expect("submit desktop run");
    let (telegram, telegram_started) = runtime
        .submit_assistant_run("gw-telegram", "main", "Telegram", "yo", "openai", "gpt-5")
        .await
        .expect("submit telegram run");

    assert!(desktop_started);
    assert!(!telegram_started, "second session on main waits its turn");
    assert_eq!(telegram.state, RunState::Queued);
    assert_eq!(telegram.queue_position, Some(1));

    runtime
        .mark_completed(&desktop.id, "desktop finished")
        .await
        .expect("complete desktop run");
    let next = runtime
        .finish_assistant_run(&desktop.id)
        .await
        .expect("advance lane");
    assert_eq!(next.as_deref(), Some(telegram.id.as_str()));
    let telegram = runtime.get_run(&telegram.id).await.expect("reload");
    assert_eq!(telegram.state, RunState::Running);
}

#[tokio::test]
async fn reset_deletes_a_conversations_runs_but_an_unfinished_synthesis() {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("connect runtime test sqlite");
    run_migrations(&pool).await.expect("run migrations");
    let pool = Arc::new(pool);
    let runtime = AgentRuntime::new(pool.clone());
    let mut runs = Vec::new();
    for title in ["running", "queued", "synthesizing", "synthesized"] {
        let (run, _) = runtime
            .submit_assistant_run("conv-1", "conv-1", title, title, "openai", "gpt-5")
            .await
            .expect("submit run");
        runs.push(run.id);
    }
    sqlx::query("UPDATE runtime_runs SET source='project_synthesis' WHERE id IN (?,?)")
        .bind(&runs[2])
        .bind(&runs[3])
        .execute(pool.as_ref())
        .await
        .expect("mark synthesis runs");
    sqlx::query("UPDATE runtime_runs SET state='completed' WHERE id=?")
        .bind(&runs[3])
        .execute(pool.as_ref())
        .await
        .expect("finish one synthesis");

    runtime
        .delete_session_runs("conv-1")
        .await
        .expect("reset runs");

    let left: Vec<String> = sqlx::query_scalar("SELECT id FROM runtime_runs")
        .fetch_all(pool.as_ref())
        .await
        .expect("remaining runs");
    assert_eq!(left, vec![runs[2].clone()]);
}

#[tokio::test]
async fn a_run_deleted_by_a_reset_as_it_finishes_still_frees_its_lane() {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("connect runtime test sqlite");
    run_migrations(&pool).await.expect("run migrations");
    let pool = Arc::new(pool);
    let runtime = AgentRuntime::new(pool.clone());
    let mut runs = Vec::new();
    for title in ["finishing", "waiting"] {
        let (run, _) = runtime
            .submit_assistant_run("conv-1", "conv-1", title, title, "openai", "gpt-5")
            .await
            .expect("submit run");
        runs.push(run.id);
    }
    sqlx::query("UPDATE runtime_runs SET source='project_synthesis'")
        .execute(pool.as_ref())
        .await
        .expect("mark synthesis runs");
    runtime
        .mark_completed(&runs[0], "answer")
        .await
        .expect("complete the first run");

    // The session is reset after the run completed but before its lane moved on.
    runtime
        .delete_session_runs("conv-1")
        .await
        .expect("reset runs");

    let next = runtime
        .finish_assistant_run(&runs[0])
        .await
        .expect("finish the deleted run");
    assert_eq!(next.as_deref(), Some(runs[1].as_str()));
    assert!(runtime.is_admitted("conv-1", &runs[1]).await);
}

#[tokio::test]
async fn a_reset_drops_the_ordinary_runs_queued_behind_a_synthesis() {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("connect runtime test sqlite");
    run_migrations(&pool).await.expect("run migrations");
    let pool = Arc::new(pool);
    let runtime = AgentRuntime::new(pool.clone());
    let (synthesis, _) = runtime
        .submit_assistant_run("desktop", "desktop", "s", "s", "openai", "gpt-5")
        .await
        .expect("submit synthesis");
    sqlx::query("UPDATE runtime_runs SET source='project_synthesis' WHERE id=?")
        .bind(&synthesis.id)
        .execute(pool.as_ref())
        .await
        .expect("mark synthesis run");
    let (queued, _) = runtime
        .submit_assistant_run("desktop", "desktop", "q", "q", "openai", "gpt-5")
        .await
        .expect("submit queued run");

    let deleted = runtime
        .delete_session_runs("desktop")
        .await
        .expect("reset runs");
    assert_eq!(deleted, vec![queued.id.clone()]);
    assert!(!runtime.is_admitted("desktop", &queued.id).await);

    runtime
        .mark_completed(&synthesis.id, "answer")
        .await
        .expect("complete synthesis");
    let next = runtime
        .finish_assistant_run(&synthesis.id)
        .await
        .expect("finish synthesis");
    assert_eq!(next, None);
    let (after, start_now) = runtime
        .submit_assistant_run("desktop", "desktop", "a", "a", "openai", "gpt-5")
        .await
        .expect("submit after reset");
    assert!(start_now, "the lane is free for {}", after.id);
}

#[tokio::test]
async fn a_queued_run_deleted_after_the_reset_check_is_skipped() {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("connect runtime test sqlite");
    run_migrations(&pool).await.expect("run migrations");
    let pool = Arc::new(pool);
    let runtime = AgentRuntime::new(pool.clone());
    let mut runs = Vec::new();
    for title in ["running", "gone", "next"] {
        let (run, _) = runtime
            .submit_assistant_run("conv-1", "conv-1", title, title, "openai", "gpt-5")
            .await
            .expect("submit run");
        runs.push(run.id);
    }
    // A row removed behind the lanes' back is passed over, not started.
    sqlx::query("DELETE FROM runtime_runs WHERE id=?")
        .bind(&runs[1])
        .execute(pool.as_ref())
        .await
        .expect("delete queued row");
    runtime
        .mark_completed(&runs[0], "done")
        .await
        .expect("complete first run");
    let next = runtime
        .finish_assistant_run(&runs[0])
        .await
        .expect("finish first run");
    assert_eq!(next.as_deref(), Some(runs[2].as_str()));
}
