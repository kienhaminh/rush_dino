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
        anthropic_content: None,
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
fn main_and_background_sessions_keep_their_rules() {
    assert!(accepts_new_work(
        "desktop",
        DESKTOP_CONVERSATION_ID,
        DESKTOP_CONVERSATION_ID,
        false
    ));
    assert!(!accepts_new_work(
        "desktop",
        "old-desktop",
        "old-desktop",
        false
    ));
    assert!(accepts_new_work("background", "bg-1", "bg-1", true));
    assert!(!accepts_new_work("background", "bg-1", "bg-1", false));
    assert!(!accepts_new_work("background", "bg-1", "other", true));
}

#[tokio::test]
async fn runtime_events_persist_tool_outcomes_without_a_transport_sink() {
    use std::sync::Arc;

    use tokio::sync::mpsc;

    use crate::{react_loop::StreamingEvent, runtime::AgentRuntime};

    let runtime = Arc::new(AgentRuntime::in_memory().await.0);
    let (run, _) = runtime
        .submit_assistant_run("session", "conversation", "Test", "test", "test", "test")
        .await
        .expect("submit run");
    let (tx, rx) = mpsc::channel(16);
    for (tool, is_error) in [("read", false), ("shell", true)] {
        tx.send(StreamingEvent::ToolStart {
            tool_call_id: tool.to_owned(),
            tool_name: tool.to_owned(),
            args: serde_json::json!({}),
        })
        .await
        .expect("queue tool start");
        tx.send(StreamingEvent::ToolEnd {
            tool_call_id: tool.to_owned(),
            tool_name: tool.to_owned(),
            result: "tool result".to_owned(),
            is_error,
        })
        .await
        .expect("queue tool end");
    }
    drop(tx);

    super::forward_runtime_events(runtime.clone(), run.id.clone(), rx).await;

    let detail = runtime
        .get_run_detail(&run.id, 20)
        .await
        .expect("run detail");
    assert!(detail.snapshot.active_tool.is_none());
    let tools: Vec<_> = detail
        .events
        .iter()
        .filter_map(|event| {
            event
                .tool_name
                .as_deref()
                .map(|tool| (event.event_type.as_str(), tool))
        })
        .collect();
    for expected in [
        ("tool_started", "read"),
        ("tool_finished", "read"),
        ("tool_started", "shell"),
        ("tool_failed", "shell"),
    ] {
        assert!(tools.contains(&expected), "missing {expected:?}: {tools:?}");
    }
}

mod recovery {
    use tokio::sync::oneshot;

    use super::super::PendingAssistantRuns;
    use crate::engine::{AssistantRunJob, AssistantRunOutput};
    use crate::runtime::{AgentRuntime, AssistantRunParams, RunOriginMetadata, RunState};

    type Reply = oneshot::Receiver<Result<AssistantRunOutput, String>>;

    async fn insert(runtime: &AgentRuntime, run_id: &str) {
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
                    origin: RunOriginMetadata::default(),
                    parent_session_id: None,
                    parent_run_id: None,
                    selected_skills: &[],
                },
            )
            .await
            .expect("insert run");
    }

    fn job(run_id: &str) -> (AssistantRunJob, Reply) {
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
            model_selection: None,
            permission_policy: Default::default(),
            permission_task: None,
            permission_verified: false,
            mission_id: None,
            oversight: None,
            recovery_attempt: 0,
            completion_tx: Some(tx),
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
            .start_admitted_run("orphan", "conv-1")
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
