use super::*;
use crate::InputRequestStatus;

#[tokio::test]
async fn assistant_runs_queue_fifo_and_renumber_after_abort() {
    let runtime = AgentRuntime::in_memory().await.0;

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
    let runtime = AgentRuntime::in_memory().await.0;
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
    let runtime = AgentRuntime::in_memory().await.0;

    let (desktop, desktop_started) = runtime
        .submit_assistant_run("ws-desktop", "main", "Desktop", "hi", "openai", "gpt-5")
        .await
        .expect("submit desktop run");
    let (second, second_started) = runtime
        .submit_assistant_run("gw-second", "main", "Second", "yo", "openai", "gpt-5")
        .await
        .expect("submit second run");

    assert!(desktop_started);
    assert!(!second_started, "second session on main waits its turn");
    assert_eq!(second.state, RunState::Queued);
    assert_eq!(second.queue_position, Some(1));

    runtime
        .mark_completed(&desktop.id, "desktop finished")
        .await
        .expect("complete desktop run");
    let next = runtime
        .finish_assistant_run(&desktop.id)
        .await
        .expect("advance lane");
    assert_eq!(next.as_deref(), Some(second.id.as_str()));
    let second = runtime.get_run(&second.id).await.expect("reload");
    assert_eq!(second.state, RunState::Running);
}

#[tokio::test]
async fn reset_deletes_a_conversations_running_queued_and_completed_runs() {
    let (runtime, pool) = AgentRuntime::in_memory().await;
    let mut runs = Vec::new();
    for title in ["running", "queued", "completed"] {
        let (run, _) = runtime
            .submit_assistant_run("conv-1", "conv-1", title, title, "openai", "gpt-5")
            .await
            .expect("submit run");
        runs.push(run.id);
    }
    sqlx::query("UPDATE runtime_runs SET state='completed' WHERE id=?")
        .bind(&runs[2])
        .execute(pool.as_ref())
        .await
        .expect("finish one run");

    runtime
        .delete_session_runs("conv-1")
        .await
        .expect("reset runs");

    let left: Vec<String> = sqlx::query_scalar("SELECT id FROM runtime_runs")
        .fetch_all(pool.as_ref())
        .await
        .expect("remaining runs");
    assert!(left.is_empty(), "reset left runs behind: {left:?}");
}

#[tokio::test]
async fn a_run_deleted_by_a_reset_as_it_finishes_still_frees_its_lane() {
    let runtime = AgentRuntime::in_memory().await.0;
    let mut runs = Vec::new();
    for title in ["finishing", "waiting"] {
        let (run, _) = runtime
            .submit_assistant_run("conv-1", "conv-1", title, title, "openai", "gpt-5")
            .await
            .expect("submit run");
        runs.push(run.id);
    }
    runtime
        .mark_completed(&runs[0], "answer")
        .await
        .expect("complete the first run");

    // The session is reset after the run completed but before its lane moved on.
    runtime
        .delete_session_runs("conv-1")
        .await
        .expect("reset runs");
    let (after, started) = runtime
        .submit_assistant_run("conv-1", "conv-1", "After", "after", "openai", "gpt-5")
        .await
        .expect("submit after reset");
    assert!(!started, "the finishing worker still holds the lane");

    let next = runtime
        .finish_assistant_run(&runs[0])
        .await
        .expect("finish the deleted run");
    assert_eq!(next.as_deref(), Some(after.id.as_str()));
    assert!(runtime.is_admitted("conv-1", &after.id).await);
    assert!(!runtime.is_admitted("conv-1", &runs[1]).await);
}

#[tokio::test]
async fn a_queued_run_deleted_after_the_reset_check_is_skipped() {
    let (runtime, pool) = AgentRuntime::in_memory().await;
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

#[tokio::test]
async fn a_reset_hands_back_only_the_runs_it_took_out_of_the_queue() {
    let runtime = AgentRuntime::in_memory().await.0;
    let mut runs = Vec::new();
    for title in ["active", "queued"] {
        let (run, _) = runtime
            .submit_assistant_run("conv-1", "conv-1", title, title, "openai", "gpt-5")
            .await
            .expect("submit run");
        runs.push(run.id);
    }

    // The active run keeps its worker, which releases the lane when it ends;
    // only the queued run's job is the reset's to drop.
    let dequeued = runtime
        .delete_session_runs("conv-1")
        .await
        .expect("reset runs");
    assert_eq!(dequeued, vec![runs[1].clone()]);
    assert!(runtime.is_admitted("conv-1", &runs[0]).await);
}

#[tokio::test]
async fn moving_the_lane_on_passes_over_a_queued_row_already_gone() {
    let (runtime, pool) = AgentRuntime::in_memory().await;
    let mut runs = Vec::new();
    for title in ["active", "next", "gone"] {
        let (run, _) = runtime
            .submit_assistant_run("conv-1", "conv-1", title, title, "openai", "gpt-5")
            .await
            .expect("submit run");
        runs.push(run.id);
    }
    sqlx::query("DELETE FROM runtime_runs WHERE id=?")
        .bind(&runs[2])
        .execute(pool.as_ref())
        .await
        .expect("delete the last queued row");
    runtime
        .mark_completed(&runs[0], "done")
        .await
        .expect("complete first run");

    let next = runtime
        .finish_assistant_run(&runs[0])
        .await
        .expect("renumbering skips the missing row");
    assert_eq!(next.as_deref(), Some(runs[1].as_str()));
}

/// Makes every write to `run_id`'s row fail while the row stays.
async fn refuse_writes_to(pool: &sqlx::SqlitePool, run_id: &str) {
    sqlx::query(&format!(
        "CREATE TRIGGER fail_patch BEFORE UPDATE ON runtime_runs WHEN OLD.id = '{run_id}' \
         BEGIN SELECT RAISE(ABORT, 'refused'); END"
    ))
    .execute(pool)
    .await
    .expect("create trigger");
}

async fn allow_writes(pool: &sqlx::SqlitePool) {
    sqlx::query("DROP TRIGGER fail_patch")
        .execute(pool)
        .await
        .expect("drop trigger");
}

async fn insert_run(runtime: &AgentRuntime, run_id: &str) {
    insert_run_from(runtime, run_id, None).await;
}

async fn insert_run_from(runtime: &AgentRuntime, run_id: &str, source: Option<&str>) {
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

#[tokio::test]
async fn a_failed_admission_to_an_idle_lane_leaves_it_free() {
    let (runtime, pool) = AgentRuntime::in_memory().await;
    insert_run(&runtime, "refused").await;
    refuse_writes_to(&pool, "refused").await;
    assert!(runtime
        .start_admitted_run("refused", "conv-1")
        .await
        .is_err());
    allow_writes(&pool).await;

    assert!(!runtime.is_admitted("conv-1", "refused").await);
    insert_run(&runtime, "next").await;
    let (_, start_now) = runtime
        .start_admitted_run("next", "conv-1")
        .await
        .expect("admit next");
    assert!(start_now);
}

#[tokio::test]
async fn a_failed_admission_to_a_busy_lane_keeps_the_queue_in_order() {
    let (runtime, pool) = AgentRuntime::in_memory().await;
    for run_id in ["active", "first"] {
        insert_run(&runtime, run_id).await;
        runtime
            .start_admitted_run(run_id, "conv-1")
            .await
            .expect("admit");
    }
    insert_run(&runtime, "refused").await;
    refuse_writes_to(&pool, "refused").await;
    assert!(runtime
        .start_admitted_run("refused", "conv-1")
        .await
        .is_err());
    allow_writes(&pool).await;
    insert_run(&runtime, "second").await;
    runtime
        .start_admitted_run("second", "conv-1")
        .await
        .expect("admit second");

    assert!(!runtime.is_admitted("conv-1", "refused").await);
    let mut order = Vec::new();
    let mut finished = "active".to_owned();
    while let Some(next) = runtime
        .finish_assistant_run(&finished)
        .await
        .expect("move the lane on")
    {
        order.push(next.clone());
        finished = next;
    }
    assert_eq!(order, ["first", "second"]);
}

#[tokio::test]
async fn waiting_on_a_run_wakes_on_completion_and_leaves_no_waiter_behind() {
    let runtime = std::sync::Arc::new(AgentRuntime::in_memory().await.0);
    let (run, _) = runtime
        .submit_assistant_run("session-w", "conv-w", "Wait", "one", "openai", "gpt-5")
        .await
        .expect("submit run");

    let waiting = {
        let runtime = runtime.clone();
        let id = run.id.clone();
        tokio::spawn(async move {
            runtime
                .wait_for_run(&id, Duration::from_secs(20), true)
                .await
        })
    };
    tokio::time::sleep(Duration::from_millis(50)).await;
    let started = Instant::now();
    runtime
        .mark_completed(&run.id, "done")
        .await
        .expect("complete run");
    let finished = waiting.await.expect("join").expect("wait");
    assert_eq!(finished.state, RunState::Completed);
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "the wait missed the completion"
    );
    assert_eq!(runtime.waiting_runs().await, 0, "the waiter entry leaked");

    // A run already finished returns at once and registers nothing lasting.
    runtime
        .wait_for_run(&run.id, Duration::from_secs(20), true)
        .await
        .expect("wait again");
    assert_eq!(runtime.waiting_runs().await, 0);
}

#[tokio::test]
async fn a_busy_lane_does_not_hold_up_another_conversation_and_idle_lanes_are_dropped() {
    let runtime = AgentRuntime::in_memory().await.0;
    // Hold conversation A's lane, as a slow database write under its lock would.
    let held = runtime.lane("conv-a");
    let guard = held.lock().await;

    let (run_b, started) = tokio::time::timeout(
        Duration::from_secs(5),
        runtime.submit_assistant_run("session-b", "conv-b", "B", "two", "openai", "gpt-5"),
    )
    .await
    .expect("conversation B was held up by conversation A's lane")
    .expect("submit B");
    assert!(started);
    drop(guard);
    drop(held);

    runtime
        .mark_completed(&run_b.id, "done")
        .await
        .expect("complete B");
    runtime
        .finish_assistant_run(&run_b.id)
        .await
        .expect("finish B");
    let lanes = runtime.lane_snapshot();
    assert!(
        lanes.iter().all(|(id, _)| id != "conv-b"),
        "an idle lane stayed in the map"
    );
}

#[tokio::test]
async fn a_new_run_waits_behind_a_manual_conversation_operation() {
    let runtime = std::sync::Arc::new(AgentRuntime::in_memory().await.0);
    let (operation_entered_tx, operation_entered_rx) = tokio::sync::oneshot::channel();
    let (release_operation_tx, release_operation_rx) = tokio::sync::oneshot::channel();

    let operation = {
        let runtime = runtime.clone();
        tokio::spawn(async move {
            runtime
                .with_idle_conversation_lane("conv-manual", async {
                    operation_entered_tx
                        .send(())
                        .expect("report that manual work holds the lane");
                    release_operation_rx
                        .await
                        .expect("release manual operation");
                    Ok(())
                })
                .await
        })
    };
    operation_entered_rx
        .await
        .expect("manual operation acquired the conversation lane");

    let duplicate = runtime
        .with_idle_conversation_lane("conv-manual", async { Ok(()) })
        .await;
    assert!(
        matches!(duplicate, Err(rushdino_common::AppError::Conflict(_))),
        "a second manual operation should not wait and compact again"
    );

    let (run_inserted_tx, run_inserted_rx) = tokio::sync::oneshot::channel();
    let queued_run = {
        let runtime = runtime.clone();
        tokio::spawn(async move {
            insert_run_for(&runtime, "after-manual", "conv-manual").await;
            run_inserted_tx.send(()).expect("report inserted run");
            runtime
                .start_admitted_run("after-manual", "conv-manual")
                .await
        })
    };
    run_inserted_rx
        .await
        .expect("new run was inserted while compaction held the lane");
    tokio::task::yield_now().await;
    assert!(
        !queued_run.is_finished(),
        "new chat should wait until manual compaction releases the lane"
    );

    release_operation_tx
        .send(())
        .expect("release the lane for the chat");
    operation
        .await
        .expect("join manual operation")
        .expect("manual operation succeeds");
    let (_, started) = queued_run
        .await
        .expect("join queued chat")
        .expect("new chat enters its lane");
    assert!(started);
}

async fn insert_run_for(runtime: &AgentRuntime, run_id: &str, conversation_id: &str) {
    runtime
        .insert_assistant_run(
            run_id,
            AssistantRunParams {
                session_id: conversation_id,
                conversation_id,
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

#[tokio::test]
async fn owner_context_execution_excludes_idle_maintenance_without_blocking_other_sessions() {
    let runtime = AgentRuntime::in_memory().await.0;
    let owner = runtime.context_lane("owner-session").lock_owned().await;
    assert!(runtime
        .with_idle_conversation_lane("owner-session", async { Ok(()) })
        .await
        .is_err());
    runtime
        .with_idle_conversation_lane("other-session", async { Ok(()) })
        .await
        .unwrap();
    drop(owner);
    runtime
        .with_idle_conversation_lane("owner-session", async { Ok(()) })
        .await
        .unwrap();
}

#[tokio::test]
async fn retire_if_idle_owned_does_not_leak_lane_on_owned_guard() {
    let runtime = AgentRuntime::in_memory().await.0;
    let guard = runtime.lock_lane_owned("owned-conv").await;
    assert_eq!(runtime.lane_snapshot().len(), 1);
    runtime.retire_if_idle_owned("owned-conv", &guard);
    drop(guard);
    assert!(
        runtime.lane_snapshot().is_empty(),
        "retire_if_idle_owned leaked lane when holding OwnedMutexGuard"
    );
}

#[tokio::test]
async fn abort_run_sees_queued_to_running_promotion_under_lane_lock() {
    let runtime = std::sync::Arc::new(AgentRuntime::in_memory().await.0);
    let (first, _) = runtime
        .submit_assistant_run("s1", "conv-toctou", "First", "one", "openai", "gpt-5")
        .await
        .unwrap();
    let (second, _) = runtime
        .submit_assistant_run("s1", "conv-toctou", "Second", "two", "openai", "gpt-5")
        .await
        .unwrap();
    assert_eq!(second.state, RunState::Queued);

    runtime.mark_completed(&first.id, "done").await.unwrap();
    let promoted = runtime.finish_assistant_run(&first.id).await.unwrap();
    assert_eq!(promoted.as_deref(), Some(second.id.as_str()));

    let outcome = runtime.abort_run(&second.id).await.unwrap();
    assert!(!outcome.removed_from_queue);
    assert!(outcome.snapshot.abort_requested);
    assert_eq!(outcome.snapshot.state, RunState::Running);
}

#[tokio::test]
async fn check_active_execution_allows_completed_parent_and_stops_aborted_parent() {
    let (runtime, pool) = AgentRuntime::in_memory().await;
    let (parent, _) = runtime
        .submit_assistant_run("s1", "desktop", "Parent", "hi", "openai", "gpt-5")
        .await
        .unwrap();
    runtime
        .mark_completed(&parent.id, "delegated")
        .await
        .unwrap();

    let child_id = uuid::Uuid::new_v4().to_string();
    runtime
        .insert_assistant_run(
            &child_id,
            AssistantRunParams {
                session_id: "inbox-scout@desktop",
                conversation_id: "inbox-scout@desktop",
                title: "child",
                input_text: "work",
                provider: "openai",
                model: "gpt-5",
                fallback_profile_id: None,
                origin: RunOriginMetadata::default(),
                parent_session_id: Some("desktop"),
                parent_run_id: Some(&parent.id),
                selected_skills: &[],
            },
        )
        .await
        .unwrap();
    runtime.mark_running(&child_id, "running").await.unwrap();

    let token = runtime.cancellation_token(&child_id).await;
    let ctx = crate::runtime_context::ToolExecutionContext {
        actor_id: "scout".to_owned(),
        run_id: Some(child_id.clone()),
        run_pool: Some(pool.clone()),
        cancellation_token: Some(token.clone()),
        ..Default::default()
    };
    crate::runtime::check_active_execution(Some(&ctx))
        .await
        .expect("completed parent must not cancel async teammate run");
    assert!(!token.is_cancelled());

    let (active_parent, _) = runtime
        .submit_assistant_run("s2", "desktop2", "ActiveParent", "hi", "openai", "gpt-5")
        .await
        .unwrap();
    let child2_id = uuid::Uuid::new_v4().to_string();
    runtime
        .insert_assistant_run(
            &child2_id,
            AssistantRunParams {
                session_id: "inbox-scout@desktop2",
                conversation_id: "inbox-scout@desktop2",
                title: "child2",
                input_text: "work",
                provider: "openai",
                model: "gpt-5",
                fallback_profile_id: None,
                origin: RunOriginMetadata::default(),
                parent_session_id: Some("desktop2"),
                parent_run_id: Some(&active_parent.id),
                selected_skills: &[],
            },
        )
        .await
        .unwrap();
    runtime.mark_running(&child2_id, "running").await.unwrap();

    let token2 = runtime.cancellation_token(&child2_id).await;
    let ctx2 = crate::runtime_context::ToolExecutionContext {
        actor_id: "scout".to_owned(),
        run_id: Some(child2_id.clone()),
        run_pool: Some(pool),
        cancellation_token: Some(token2.clone()),
        ..Default::default()
    };
    let waited = tokio::spawn(async move {
        crate::runtime::interrupt_on_abort(Some(&ctx2), std::future::pending::<Result<()>>()).await
    });
    tokio::task::yield_now().await;
    runtime.abort_run(&active_parent.id).await.unwrap();
    let res = tokio::time::timeout(Duration::from_millis(500), waited)
        .await
        .expect("event-driven cancellation must wake immediately without polling")
        .unwrap();
    assert!(res.is_err());
    assert!(token2.is_cancelled());
}
