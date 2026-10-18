use rushdino_common::models::DESKTOP_CONVERSATION_ID;

use super::accepts_new_work;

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
    use std::sync::Arc;

    use sqlx::sqlite::SqlitePoolOptions;
    use tokio::sync::oneshot;

    use super::super::PendingAssistantRuns;
    use crate::engine::{AssistantRunJob, AssistantRunOutput};
    use crate::runtime::{AgentRuntime, AssistantRunParams, RunState};

    type Reply = oneshot::Receiver<Result<AssistantRunOutput, String>>;

    async fn runtime() -> AgentRuntime {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("connect test sqlite");
        rushdino_common::db::run_migrations(&pool)
            .await
            .expect("run migrations");
        AgentRuntime::new(Arc::new(pool))
    }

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
                    origin: Default::default(),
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
            ws_event_tx: None,
            completion_tx: Some(tx),
            task_id: None,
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

    #[tokio::test]
    async fn a_run_that_is_not_admitted_leaves_no_job_behind() {
        let runtime = runtime().await;
        let pending = PendingAssistantRuns::default();
        // A reset deleted the row before the run reached the lane.
        let (job, _rx) = job("deleted");
        assert!(pending.admit(&runtime, job).await.is_err());
        assert!(pending.take("deleted").await.is_none());
    }

    #[tokio::test]
    async fn a_reset_answers_the_waiter_of_the_run_it_took_out_of_the_queue() {
        let runtime = runtime().await;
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
        let runtime = runtime().await;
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
