use std::sync::Arc;

use chrono::{Duration, Utc};

use super::{
    reconcile_stuck_runs, record_wake_outcome, sweep_and_enqueue_wakes, HeartbeatSettingsStore,
    STUCK_RUN_MINUTES,
};
use crate::{
    agent_message_store::AgentMessageStore,
    runtime::{AgentRuntime, RunState},
};

#[tokio::test]
async fn each_bot_only_wakes_for_its_own_backlog() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    let default = rushdino_common::bot_identity::main_id(&pool).await.unwrap();
    let peer = uuid::Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO bots(id,slug,inbox_enabled) VALUES(?, 'vy', 1)")
        .bind(&peer)
        .execute(&pool)
        .await
        .unwrap();
    let now = Utc::now();
    for (owner, other) in [(&default, &peer), (&peer, &default)] {
        sqlx::query("DELETE FROM routines")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO routines (id,agent_id,name,prompt,interval_secs,enabled,last_status,created_at,updated_at)
         VALUES ('failure',?1,'Private check','check',3600,1,'failed',?2,?2)")
            .bind(owner).bind(now.to_rfc3339()).execute(&pool).await.unwrap();
        assert!(super::backlog_snapshot(&pool, owner, now)
            .await
            .unwrap()
            .is_some());
        assert!(super::backlog_snapshot(&pool, other, now)
            .await
            .unwrap()
            .is_none());
    }
}

#[tokio::test]
async fn idle_bots_skip_wake_with_zero_enqueues() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    let count = sweep_and_enqueue_wakes(&pool, Utc::now(), 8).await.unwrap();
    assert_eq!(count, 0);
    let msgs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM bot_messages")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(msgs, 0);
}

#[tokio::test]
async fn wake_fires_on_backlog_change_cools_down_on_noop_and_respects_disabled() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    let now = Utc::now();
    let old = (now - Duration::minutes(30)).to_rfc3339();
    let main_id: String = sqlx::query_scalar("SELECT id FROM bots WHERE is_main = 1")
        .fetch_one(&pool)
        .await
        .unwrap();

    sqlx::query(
        "INSERT INTO routines (id, agent_id, name, prompt, interval_secs, enabled, last_status, created_at, updated_at) \
         VALUES ('r-fail-1', ?1, 'Nightly check', 'check', 3600, 1, 'failed', ?2, ?2)",
    )
    .bind(&main_id)
    .bind(&old)
    .execute(&pool)
    .await
    .unwrap();

    assert_eq!(sweep_and_enqueue_wakes(&pool, now, 8).await.unwrap(), 1);
    // Coalesced while pending.
    assert_eq!(
        sweep_and_enqueue_wakes(&pool, now + Duration::seconds(30), 8)
            .await
            .unwrap(),
        0
    );

    sqlx::query("UPDATE bot_messages SET state = 'processed' WHERE to_agent = ?1")
        .bind(&main_id)
        .execute(&pool)
        .await
        .unwrap();
    record_wake_outcome(&pool, &main_id, false, now, 300)
        .await
        .unwrap();

    // Unchanged fingerprint during 30m noop backoff -> 0 wakes.
    assert_eq!(
        sweep_and_enqueue_wakes(&pool, now + Duration::minutes(10), 8)
            .await
            .unwrap(),
        0
    );
    // After noop backoff expires -> wakes again.
    assert_eq!(
        sweep_and_enqueue_wakes(&pool, now + Duration::minutes(31), 8)
            .await
            .unwrap(),
        1
    );

    // Changing the backlog fingerprint wakes immediately even during backoff.
    sqlx::query("UPDATE bot_messages SET state = 'processed' WHERE to_agent = ?1")
        .bind(&main_id)
        .execute(&pool)
        .await
        .unwrap();
    record_wake_outcome(&pool, &main_id, false, now + Duration::minutes(31), 300)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO routines (id, agent_id, name, prompt, interval_secs, enabled, last_status, created_at, updated_at) \
         VALUES ('r-fail-2', ?1, 'Second check', 'check', 3600, 1, 'failed', ?2, ?2)",
    )
    .bind(&main_id)
    .bind(&old)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        sweep_and_enqueue_wakes(&pool, now + Duration::minutes(32), 8)
            .await
            .unwrap(),
        1
    );

    // Disabled heartbeat never enqueues.
    HeartbeatSettingsStore::new(pool.clone())
        .update(Some(false), None, None)
        .await
        .unwrap();
    sqlx::query("UPDATE bot_messages SET state = 'processed' WHERE to_agent = ?1")
        .bind(&main_id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        sweep_and_enqueue_wakes(&pool, now + Duration::hours(5), 8)
            .await
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn watchdog_fails_only_orphaned_stuck_runs_and_preserves_waiting_and_live() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    let runtime = AgentRuntime::new(Arc::new(pool.clone()));
    let inbox = AgentMessageStore::new(Arc::new(pool.clone()));
    let now = Utc::now();
    let stale = (now - Duration::minutes(STUCK_RUN_MINUTES + 5)).to_rfc3339();

    sqlx::query(
        "INSERT INTO bots (id, slug, display_name, description, system_prompt, inbox_enabled) \
         VALUES ('00000000-0000-4000-8000-000000000099', 'builder', 'Builder', 'builds', 'build', 1)",
    )
    .execute(&pool)
    .await
    .unwrap();

    for (id, conv, state) in [
        ("waiting", "c1", "waiting"),
        ("awaiting_input", "c2", "awaiting_input"),
        ("aborted", "c3", "running"),
        ("live", "c4", "running"),
        ("orphaned", "c5", "running"),
        ("orphaned_routine", "routine:m-routine", "running"),
    ] {
        sqlx::query(
            "INSERT INTO runtime_runs (id, kind, title, provider, model, conversation_id, state, abort_requested, created_at, updated_at) \
             VALUES (?1, 'assistant', ?1, 'mock', 'mock', ?2, ?3, ?4, ?5, ?5)",
        )
        .bind(id)
        .bind(conv)
        .bind(state)
        .bind(i64::from(id == "aborted"))
        .bind(&stale)
        .execute(&pool)
        .await
        .unwrap();
    }

    let _live_guard = runtime.cancellation_token("live").await;

    sqlx::query(
        "INSERT INTO bot_messages (id, queue_key, from_agent, to_agent, content, state, kind, created_at) \
         VALUES ('m-orphan', 'builder', 'main', 'builder', 'work', 'processing', 'request', ?)",
    )
    .bind(&stale)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO peer_inbox_runs (message_id, run_id) VALUES ('m-orphan', 'orphaned')")
        .execute(&pool)
        .await
        .unwrap();

    sqlx::query(
        "INSERT INTO routines (id, agent_id, name, prompt, interval_secs, enabled, created_at, updated_at) \
         VALUES ('loop-1', 'builder', 'Routine', 'do work', 3600, 1, ?, ?)",
    )
    .bind(&stale)
    .bind(&stale)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO bot_messages (id, queue_key, from_agent, to_agent, content, state, kind, loop_id, created_at) \
         VALUES ('m-routine', 'builder', 'loop', 'builder', 'routine work', 'processing', 'request', 'loop-1', ?)",
    )
    .bind(&stale)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO routine_runs (id, loop_id, agent_id, message_id, status, started_at) \
         VALUES ('lr-1', 'loop-1', 'builder', 'm-routine', 'dispatched', ?)",
    )
    .bind(&stale)
    .execute(&pool)
    .await
    .unwrap();

    let report = reconcile_stuck_runs(&pool, &inbox, &runtime, None, now)
        .await
        .unwrap();
    assert_eq!(report.failed_runs, 2);
    assert_eq!(report.failed_messages.len(), 1);
    assert_eq!(report.failed_messages[0].message_id, "m-orphan");

    let waiting_state: String =
        sqlx::query_scalar("SELECT state FROM runtime_runs WHERE id = 'waiting'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(waiting_state, "waiting");
    assert_eq!(
        runtime.get_run("awaiting_input").await.unwrap().state,
        RunState::AwaitingInput
    );
    assert_eq!(
        runtime.get_run("aborted").await.unwrap().state,
        RunState::Running
    );
    assert_eq!(
        runtime.get_run("live").await.unwrap().state,
        RunState::Running
    );
    assert_eq!(
        runtime.get_run("orphaned").await.unwrap().state,
        RunState::Failed
    );
    assert_eq!(
        runtime.get_run("orphaned_routine").await.unwrap().state,
        RunState::Failed
    );
    let msg_state: String =
        sqlx::query_scalar("SELECT state FROM bot_messages WHERE id = 'm-orphan'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(msg_state, "failed");
    let routine_msg_state: String =
        sqlx::query_scalar("SELECT state FROM bot_messages WHERE id = 'm-routine'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(routine_msg_state, "failed");
}
