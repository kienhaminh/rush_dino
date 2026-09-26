use std::sync::Arc;

use sqlx::sqlite::SqlitePoolOptions;
use tokio::time::{sleep, Duration};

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
async fn wait_for_run_returns_terminal_update_and_cached_result() {
    let runtime = Arc::new(create_runtime().await);
    let (run, _) = runtime
        .submit_assistant_run("session-2", "conv-2", "Wait", "body", "openai", "gpt-5")
        .await
        .expect("submit run");
    let run_id = run.id.clone();
    let worker = runtime.clone();

    tokio::spawn(async move {
        sleep(Duration::from_millis(50)).await;
        worker
            .mark_completed(&run_id, "done")
            .await
            .expect("complete waiting run");
        worker
            .finish_assistant_run(&run_id)
            .await
            .expect("finish waiting run");
    });

    let waited = runtime
        .wait_for_run(&run.id, Duration::from_secs(1), true)
        .await
        .expect("wait for terminal state");
    assert_eq!(waited.state, RunState::Completed);
    assert_eq!(waited.output_text.as_deref(), Some("done"));

    let cached = runtime
        .wait_for_run(&run.id, Duration::from_millis(1), true)
        .await
        .expect("read cached terminal state");
    assert_eq!(cached.state, RunState::Completed);
    assert_eq!(cached.output_text.as_deref(), Some("done"));
}

#[tokio::test]
async fn wait_for_run_returns_current_state_after_timeout() {
    let runtime = create_runtime().await;
    let (run, _) = runtime
        .submit_assistant_run("session-3", "conv-3", "Timeout", "body", "openai", "gpt-5")
        .await
        .expect("submit run");

    let snapshot = runtime
        .wait_for_run(&run.id, Duration::from_millis(10), true)
        .await
        .expect("wait with timeout");

    assert_eq!(snapshot.state, RunState::Running);
    assert!(snapshot.completed_at.is_none());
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
async fn stream_output_persists_partial_text_before_completion() {
    let runtime = create_runtime().await;
    let (run, _) = runtime
        .submit_assistant_run(
            "session-5",
            "conv-5",
            "Streaming",
            "body",
            "openai",
            "gpt-5",
        )
        .await
        .expect("submit run");

    let updated = runtime
        .record_output_text(&run.id, "partial streamed answer")
        .await
        .expect("persist partial streamed output");

    assert_eq!(updated.state, RunState::Running);
    assert_eq!(
        updated.output_text.as_deref(),
        Some("partial streamed answer")
    );

    let reloaded = runtime.get_run(&run.id).await.expect("reload run");
    assert_eq!(
        reloaded.output_text.as_deref(),
        Some("partial streamed answer")
    );
}

#[tokio::test]
async fn mark_running_transitions_queued_to_running_and_clears_queue_position() {
    let runtime = create_runtime().await;

    let (_first, _) = runtime
        .submit_assistant_run("session-mr", "conv-mr", "First", "one", "openai", "gpt-5")
        .await
        .expect("submit first");
    let (second, second_started) = runtime
        .submit_assistant_run("session-mr", "conv-mr", "Second", "two", "openai", "gpt-5")
        .await
        .expect("submit second");
    assert!(!second_started);
    assert_eq!(second.state, RunState::Queued);
    assert_eq!(second.queue_position, Some(1));

    let promoted = runtime
        .mark_running(&second.id, "promoted manually")
        .await
        .expect("mark queued run as running");
    assert_eq!(promoted.state, RunState::Running);
    assert_eq!(promoted.queue_position, None);
    assert!(promoted.started_at.is_some());
}

#[tokio::test]
async fn enqueue_lanes_independent_across_conversations() {
    let runtime = create_runtime().await;

    let (run_a1, started_a1) = runtime
        .submit_assistant_run("session-A", "conv-A", "A1", "body", "openai", "gpt-5")
        .await
        .expect("submit A1");
    let (run_b1, started_b1) = runtime
        .submit_assistant_run("session-B", "conv-B", "B1", "body", "openai", "gpt-5")
        .await
        .expect("submit B1");
    let (run_a2, started_a2) = runtime
        .submit_assistant_run("session-A", "conv-A", "A2", "body", "openai", "gpt-5")
        .await
        .expect("submit A2");
    let (run_b2, started_b2) = runtime
        .submit_assistant_run("session-B", "conv-B", "B2", "body", "openai", "gpt-5")
        .await
        .expect("submit B2");

    assert!(started_a1, "first run in conversation A starts immediately");
    assert!(started_b1, "first run in conversation B starts immediately");
    assert!(!started_a2, "second run in conversation A is queued");
    assert!(!started_b2, "second run in conversation B is queued");
    assert_eq!(run_a1.state, RunState::Running);
    assert_eq!(run_b1.state, RunState::Running);
    assert_eq!(run_a2.state, RunState::Queued);
    assert_eq!(run_a2.queue_position, Some(1));
    assert_eq!(run_b2.state, RunState::Queued);
    assert_eq!(run_b2.queue_position, Some(1));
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
async fn get_run_detail_returns_events_in_reverse_chronological_order() {
    let runtime = create_runtime().await;
    let (run, _) = runtime
        .submit_assistant_run(
            "session-evt",
            "conv-evt",
            "Events",
            "body",
            "openai",
            "gpt-5",
        )
        .await
        .expect("submit run");

    runtime
        .mark_tool_started(&run.id, "shell", Some("ls -la".to_owned()))
        .await
        .expect("mark tool started");
    runtime
        .mark_tool_finished(&run.id, "shell", false, "ok".to_owned())
        .await
        .expect("mark tool finished");
    runtime
        .mark_completed(&run.id, "done")
        .await
        .expect("complete");

    let detail = runtime
        .get_run_detail(&run.id, 100)
        .await
        .expect("get_run_detail");

    assert!(
        detail.events.len() >= 3,
        "expected at least tool_started + tool_finished + completed events, got {}",
        detail.events.len()
    );
    for window in detail.events.windows(2) {
        assert!(
            window[0].created_at >= window[1].created_at,
            "events returned newest-first: {:?} then {:?}",
            window[0].created_at,
            window[1].created_at,
        );
    }
}

#[tokio::test]
async fn submit_assistant_run_with_origin_persists_override_metadata() {
    let runtime = create_runtime().await;

    let (run, started) = runtime
        .submit_assistant_run_with_origin(AssistantRunParams {
            session_id: "session-6",
            conversation_id: "conv-6",
            title: "Override",
            input_text: "body",
            provider: "openai",
            model: "gpt-5.4",
            fallback_profile_id: Some("secondary"),
            origin: RunOriginMetadata {
                source: Some("desktop".to_owned()),
                ..RunOriginMetadata::default()
            },
        })
        .await
        .expect("submit run with overrides");

    assert!(started);
    assert_eq!(run.provider, "openai");
    assert_eq!(run.model, "gpt-5.4");
    assert_eq!(run.fallback_profile_id.as_deref(), Some("secondary"));
    assert_eq!(run.source.as_deref(), Some("desktop"));

    let reloaded = runtime.get_run(&run.id).await.expect("reload run");
    assert_eq!(reloaded.provider, "openai");
    assert_eq!(reloaded.model, "gpt-5.4");
    assert_eq!(reloaded.fallback_profile_id.as_deref(), Some("secondary"));
    assert_eq!(reloaded.source.as_deref(), Some("desktop"));
}
