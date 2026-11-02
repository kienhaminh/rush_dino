use rushdino_common::models::DESKTOP_CONVERSATION_ID;

use super::accepts_new_work;

#[tokio::test]
async fn assistant_usage_metrics_record_the_execution_provider_and_model() {
    use rushdino_providers::types::{ChatResponse, Usage};

    let (_runtime, pool) = crate::runtime::AgentRuntime::in_memory().await;
    let metrics = crate::usage_metrics_store::UsageMetricsStore::new(pool.clone());
    sqlx::query(
        "INSERT INTO conversations (id, title, source, created_at, updated_at) \
         VALUES ('assistant-conversation', 'Assistant test', 'test', datetime('now'), datetime('now'))",
    )
    .execute(pool.as_ref())
    .await
    .expect("conversation row");
    let response = ChatResponse {
        content: "done".to_owned(),
        tool_calls: Vec::new(),
        rich_content: None,
        usage: Some(Usage {
            prompt_tokens: 13,
            completion_tokens: 5,
            total_tokens: 18,
            ..Usage::default()
        }),
        finish_reason: "stop".to_owned(),
        total_ms: Some(120),
        ttft_ms: Some(35),
        thinking: None,
    };
    let execution_identity = crate::tracing::ModelIdentity {
        provider: "openai-codex".to_owned(),
        model: "gpt-6.1-terra".to_owned(),
        auth_method: "oauth".to_owned(),
    };

    crate::engine::persist_usage_metric_from_execution(
        &metrics,
        "assistant-conversation",
        &response,
        &execution_identity,
    )
    .await;

    let row = sqlx::query(
        "SELECT provider, model, auth_method, prompt_tokens, completion_tokens, total_tokens, ttft_ms, total_ms \
         FROM usage_metrics WHERE conversation_id = ?1",
    )
    .bind("assistant-conversation")
    .fetch_one(pool.as_ref())
    .await
    .expect("usage row");
    use sqlx::Row;
    assert_eq!(row.get::<String, _>("provider"), "openai-codex");
    assert_eq!(row.get::<String, _>("model"), "gpt-6.1-terra");
    assert_eq!(row.get::<String, _>("auth_method"), "oauth");
    assert_eq!(row.get::<i64, _>("prompt_tokens"), 13);
    assert_eq!(row.get::<i64, _>("completion_tokens"), 5);
    assert_eq!(row.get::<i64, _>("total_tokens"), 18);
    assert_eq!(row.get::<i64, _>("ttft_ms"), 35);
    assert_eq!(row.get::<i64, _>("total_ms"), 120);
}

#[test]
fn only_unbound_studio_sessions_take_foreground_runs() {
    assert!(accepts_new_work(
        "studio", false, "studio-a", "studio-a", false
    ));
    // A bound session sends Project requests through Main instead.
    assert!(!accepts_new_work(
        "studio", true, "studio-a", "studio-a", false
    ));
}

#[test]
fn studio_sessions_refuse_background_runs() {
    assert!(!accepts_new_work(
        "studio", false, "studio-a", "studio-a", true
    ));
    assert!(!accepts_new_work(
        "studio", true, "studio-a", "studio-a", true
    ));
}

#[test]
fn other_project_chats_stay_read_only() {
    assert!(!accepts_new_work("user", true, "chat-a", "chat-a", false));
}

#[test]
fn main_and_background_sessions_keep_their_rules() {
    assert!(accepts_new_work(
        "desktop",
        false,
        DESKTOP_CONVERSATION_ID,
        DESKTOP_CONVERSATION_ID,
        false
    ));
    assert!(!accepts_new_work(
        "desktop",
        false,
        "old-desktop",
        "old-desktop",
        false
    ));
    assert!(accepts_new_work("background", false, "bg-1", "bg-1", true));
    assert!(!accepts_new_work(
        "background",
        false,
        "bg-1",
        "bg-1",
        false
    ));
    assert!(!accepts_new_work(
        "background",
        false,
        "bg-1",
        "other",
        true
    ));
}

mod recovery {
    use tokio::sync::oneshot;

    use super::super::PendingAssistantRuns;
    use crate::engine::{AssistantRunJob, AssistantRunOutput};
    use crate::runtime::{
        AgentRuntime, AssistantRunParams, RunOriginMetadata, RunState, PROJECT_SYNTHESIS_SOURCE,
    };

    type Reply = oneshot::Receiver<Result<AssistantRunOutput, String>>;

    async fn insert(runtime: &AgentRuntime, run_id: &str) {
        insert_from(runtime, run_id, None).await;
    }

    async fn insert_from(runtime: &AgentRuntime, run_id: &str, source: Option<&str>) {
        runtime
            .insert_assistant_run(
                run_id,
                AssistantRunParams {
                    session_id: "conv-1",
                    conversation_id: "conv-1",
                    title: run_id,
                    input_text: run_id,
                    provider: "openai",
                    model: "gpt-5",
                    fallback_profile_id: None,
                    origin: RunOriginMetadata {
                        source: source.map(str::to_owned),
                    },
                    parent_session_id: None,
                    parent_run_id: None,
                    selected_skills: &[],
                },
            )
            .await
            .expect("insert run");
    }

    fn job(run_id: &str) -> (AssistantRunJob, Reply) {
        job_from(run_id, None)
    }

    fn job_from(run_id: &str, source: Option<&str>) -> (AssistantRunJob, Reply) {
        let (tx, rx) = oneshot::channel();
        let job = AssistantRunJob {
            run_id: run_id.to_owned(),
            session_id: "conv-1".to_owned(),
            conversation_id: "conv-1".to_owned(),
            user_input: run_id.to_owned(),
            provider_override: None,
            provider_name: "openai".to_owned(),
            model: "gpt-5".to_owned(),
            thinking_level_override: None,
            ws_event_tx: None,
            completion_tx: Some(tx),
            task_id: None,
            source: source.map(str::to_owned),
        };
        (job, rx)
    }

    /// Inserts `run_id` and admits it with a held job.
    async fn admit(
        runtime: &AgentRuntime,
        pending: &PendingAssistantRuns,
        run_id: &str,
    ) -> (bool, Reply) {
        insert(runtime, run_id).await;
        let (job, rx) = job(run_id);
        let (_, start_now) = pending.admit(runtime, job).await.expect("admit");
        (start_now, rx)
    }

    /// Refuses every write that would start a run, leaving others through.
    async fn refuse_starts(pool: &sqlx::SqlitePool) {
        sqlx::query(
            "CREATE TRIGGER refuse_start BEFORE UPDATE ON runtime_runs \
             WHEN NEW.state = 'running' BEGIN SELECT RAISE(ABORT, 'refused'); END",
        )
        .execute(pool)
        .await
        .expect("create trigger");
    }

    async fn allow_starts(pool: &sqlx::SqlitePool) {
        sqlx::query("DROP TRIGGER refuse_start")
            .execute(pool)
            .await
            .expect("drop trigger");
    }

    #[tokio::test]
    async fn a_run_refused_its_lane_is_failed() {
        let (runtime, pool) = AgentRuntime::in_memory().await;
        let pending = PendingAssistantRuns::default();
        insert(&runtime, "refused").await;
        refuse_starts(&pool).await;

        let (held, _rx) = job("refused");
        assert!(pending.admit(&runtime, held).await.is_err());
        assert!(pending.take("refused").await.is_none());
        let run = runtime.get_run("refused").await.expect("run");
        assert_eq!(run.state, RunState::Failed);
    }

    #[tokio::test]
    async fn a_synthesis_refused_its_lane_stays_queued_for_the_next_dispatch() {
        let (runtime, pool) = AgentRuntime::in_memory().await;
        let pending = PendingAssistantRuns::default();
        insert_from(&runtime, "synthesis", Some(PROJECT_SYNTHESIS_SOURCE)).await;
        refuse_starts(&pool).await;

        let (held, _rx) = job_from("synthesis", Some(PROJECT_SYNTHESIS_SOURCE));
        assert!(pending.admit(&runtime, held).await.is_err());
        assert!(pending.take("synthesis").await.is_none());
        let run = runtime.get_run("synthesis").await.expect("run");
        assert_eq!(run.state, RunState::Queued);

        allow_starts(&pool).await;
        let (held, _rx) = job_from("synthesis", Some(PROJECT_SYNTHESIS_SOURCE));
        let (_, started) = pending.admit(&runtime, held).await.expect("admit again");
        assert!(started);
    }

    #[tokio::test]
    async fn a_run_whose_admission_read_fails_is_failed() {
        let runtime = AgentRuntime::in_memory().await.0;
        let pending = PendingAssistantRuns::default();
        insert(&runtime, "unread").await;
        runtime.fail_next_reads(1);

        let (held, _rx) = job("unread");
        assert!(pending.admit(&runtime, held).await.is_err());
        assert!(pending.take("unread").await.is_none());
        let run = runtime.get_run("unread").await.expect("run");
        assert_eq!(run.state, RunState::Failed);
    }

    #[tokio::test]
    async fn a_run_whose_rows_stay_unreadable_through_admission_is_failed() {
        let runtime = AgentRuntime::in_memory().await.0;
        let pending = PendingAssistantRuns::default();
        insert(&runtime, "unread").await;
        runtime.fail_next_reads(3);

        let (held, _rx) = job("unread");
        assert!(pending.admit(&runtime, held).await.is_err());
        runtime.fail_next_reads(0);
        let run = runtime.get_run("unread").await.expect("run");
        assert_eq!(run.state, RunState::Failed);
        assert_eq!(
            run.error.as_deref(),
            Some("The run could not enter its conversation lane.")
        );
    }

    #[tokio::test]
    async fn an_aborted_run_whose_admission_read_fails_ends_aborted() {
        let (runtime, pool) = AgentRuntime::in_memory().await;
        let pending = PendingAssistantRuns::default();
        insert(&runtime, "aborting").await;
        sqlx::query("UPDATE runtime_runs SET abort_requested=1 WHERE id='aborting'")
            .execute(pool.as_ref())
            .await
            .expect("request abort");
        runtime.fail_next_reads(1);

        let (held, _rx) = job("aborting");
        assert!(pending.admit(&runtime, held).await.is_err());
        let run = runtime.get_run("aborting").await.expect("run");
        assert_eq!(run.state, RunState::Aborted);
    }

    #[tokio::test]
    async fn a_synthesis_whose_admission_read_fails_stays_queued_for_the_next_dispatch() {
        let runtime = AgentRuntime::in_memory().await.0;
        let pending = PendingAssistantRuns::default();
        insert_from(&runtime, "synthesis", Some(PROJECT_SYNTHESIS_SOURCE)).await;
        runtime.fail_next_reads(1);

        let (held, _rx) = job_from("synthesis", Some(PROJECT_SYNTHESIS_SOURCE));
        assert!(pending.admit(&runtime, held).await.is_err());
        assert!(pending.take("synthesis").await.is_none());
        let run = runtime.get_run("synthesis").await.expect("run");
        assert_eq!(run.state, RunState::Queued);

        let (held, _rx) = job_from("synthesis", Some(PROJECT_SYNTHESIS_SOURCE));
        let (_, started) = pending.admit(&runtime, held).await.expect("admit again");
        assert!(started);
    }

    #[tokio::test]
    async fn a_run_that_is_not_admitted_leaves_no_job_behind() {
        let runtime = AgentRuntime::in_memory().await.0;
        let pending = PendingAssistantRuns::default();
        // A reset deleted the row before the run reached the lane.
        let (job, _rx) = job("deleted");
        assert!(pending.admit(&runtime, job).await.is_err());
        assert!(pending.take("deleted").await.is_none());
    }

    #[tokio::test]
    async fn a_reset_answers_the_waiter_of_the_run_it_took_out_of_the_queue() {
        let runtime = AgentRuntime::in_memory().await.0;
        let pending = PendingAssistantRuns::default();
        let (started, _active) = admit(&runtime, &pending, "active").await;
        assert!(started);
        pending.take("active").await.expect("the worker takes it");
        let (started, queued) = admit(&runtime, &pending, "queued").await;
        assert!(!started);

        let cleared = runtime.delete_session_runs("conv-1").await.expect("reset");
        pending.clear(&cleared).await;
        let answer = queued.await.expect("the waiter is answered");
        assert_eq!(
            answer.err().as_deref(),
            Some("run cleared by a session reset")
        );

        // The active run's worker moves the lane on, and the chat takes work.
        runtime
            .finish_assistant_run("active")
            .await
            .expect("finish the active run");
        let (started, _) = admit(&runtime, &pending, "after").await;
        assert!(started);
    }

    #[tokio::test]
    async fn the_lane_fails_and_passes_a_run_without_a_job() {
        let runtime = AgentRuntime::in_memory().await.0;
        let pending = PendingAssistantRuns::default();
        admit(&runtime, &pending, "active").await;
        pending.take("active").await.expect("the worker takes it");
        insert(&runtime, "orphan").await;
        runtime
            .start_admitted_run("orphan", "conv-1", None)
            .await
            .expect("queue a run with no job");
        admit(&runtime, &pending, "next").await;

        runtime
            .mark_completed("active", "done")
            .await
            .expect("complete");
        let moved_to = runtime
            .finish_assistant_run("active")
            .await
            .expect("finish");
        let next = pending
            .next_job(&runtime, moved_to)
            .await
            .expect("a job to run");
        assert_eq!(next.run_id, "next");
        let orphan = runtime.get_run("orphan").await.expect("orphan run");
        assert_eq!(orphan.state, RunState::Failed);
    }
}

#[test]
fn streamed_output_is_written_at_most_once_per_interval_and_flushed_at_the_end() {
    use super::OutputThrottle;
    use std::time::{Duration, Instant};

    let start = Instant::now();
    let mut throttle = OutputThrottle::new(Duration::from_millis(500));
    assert!(!throttle.pending(), "nothing streamed yet");

    // The first chunk is written at once so readers see the reply begin.
    assert!(throttle.push(start));
    throttle.written(start);
    // Later chunks inside the interval wait.
    for ms in [10, 100, 499] {
        assert!(!throttle.push(start + Duration::from_millis(ms)), "{ms}ms");
    }
    assert!(throttle.pending(), "unwritten chunks are remembered");
    // The next chunk after the interval is written.
    assert!(throttle.push(start + Duration::from_millis(500)));
    throttle.written(start + Duration::from_millis(500));
    assert!(!throttle.pending());

    // A chunk the interval held back is still pending when the stream ends.
    assert!(!throttle.push(start + Duration::from_millis(600)));
    assert!(throttle.pending());
}
