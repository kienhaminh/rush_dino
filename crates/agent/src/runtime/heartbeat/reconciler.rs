//! Deterministic, zero-LLM-token self-healing reconciler for infrastructure invariants:
//! 1. Orphaned stuck `runtime_runs` (`queued` / `running`, non-aborted, never `waiting`, no live
//!    in-process token or lane slot, stale >= 10 min) are marked failed, their processes stopped,
//!    and linked `agent_messages` / `agent_loop_runs` rows reconciled.
//! 2. Stalled Board tasks (`in_progress` >= 6h, assigned, no active `task_waits`, no active
//!    `runtime_runs` or pending/processing inbox messages for that bot) receive bounded Board
//!    inbox wakes through `InboxDispatcher` preserving full origin provenance, with durable nudge
//!    state immune to `bot_tasks.updated_at` churn, and escalate cleanly to
//!    `bot_tasks.status = 'needs_you'` after `MAX_STALL_NUDGES`.
//!
//! Overdue `task_waits` remain solely owned by `task_waits::tick`.
//! Unanswered user turns never wake blind detached LLM conversations.

use std::collections::HashSet;

use chrono::{DateTime, Duration, Utc};
use rushdino_common::Result;
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use crate::{
    agent_loops::AgentLoopStore,
    agent_message_store::{insert_structured, AgentMessageStore, SendMessageOptions},
    background_processes::{reason, BackgroundProcesses},
    runtime::{AgentRuntime, RunState},
    team_board::BOARD_SENDER,
};

pub const MIN_RECONCILE_INTERVAL_SECS: i64 = 60;
pub const MAX_RECONCILE_INTERVAL_SECS: i64 = 86_400;
pub const STUCK_RUN_MINUTES: i64 = 10;
pub const STALL_TASK_HOURS: i64 = 6;
pub const MAX_STALL_NUDGES: i64 = 2;

const STUCK_RUN_ERROR: &str =
    "Run was orphaned (no active worker handle) and marked failed by the runtime watchdog.";

/// A teammate inbox message whose orphaned runtime run was failed by the watchdog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StalledRunFailure {
    pub message_id: String,
    pub bot_id: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReconcileReport {
    pub failed_runs: usize,
    pub nudged_tasks: usize,
    pub escalated_tasks: usize,
    pub failed_messages: Vec<StalledRunFailure>,
}

fn nudge_cooldown_hours(nudge_count: i64) -> i64 {
    match nudge_count {
        0 | 1 => 2,
        _ => 4,
    }
}

/// Runs both deterministic infrastructure checks if heartbeat and self-healing are enabled.
pub async fn reconcile_runtime_and_tasks(
    pool: &SqlitePool,
    messages: &AgentMessageStore,
    runtime: Option<&AgentRuntime>,
    processes: Option<&BackgroundProcesses>,
    now: DateTime<Utc>,
) -> Result<ReconcileReport> {
    let settings: (bool, bool) =
        sqlx::query_as("SELECT enabled, self_heal_enabled FROM heartbeat_settings WHERE id=1")
            .fetch_one(pool)
            .await?;
    if !settings.0 || !settings.1 {
        return Ok(ReconcileReport::default());
    }

    let mut report = ReconcileReport::default();
    if let Some(runtime) = runtime {
        let (failed_runs, failed_messages) =
            reconcile_stuck_runs(pool, messages, runtime, processes, now).await?;
        report.failed_runs = failed_runs;
        report.failed_messages = failed_messages;
    }
    let (nudged_tasks, escalated_tasks) = reconcile_stalled_tasks(pool, messages, now).await?;
    report.nudged_tasks = nudged_tasks;
    report.escalated_tasks = escalated_tasks;
    Ok(report)
}

async fn reconcile_stuck_runs(
    pool: &SqlitePool,
    messages: &AgentMessageStore,
    runtime: &AgentRuntime,
    processes: Option<&BackgroundProcesses>,
    now: DateTime<Utc>,
) -> Result<(usize, Vec<StalledRunFailure>)> {
    let now_str = now.to_rfc3339();
    // Strictly exclude `state = 'waiting'`, `awaiting_input`, `awaiting_approval`, and `abort_requested = 1`.
    let rows = sqlx::query(
        r#"
        SELECT id, conversation_id
        FROM runtime_runs
        WHERE state IN ('queued', 'running')
          AND abort_requested = 0
          AND julianday(updated_at) <= julianday(?1) - (?2 / 1440.0)
        LIMIT 50
        "#,
    )
    .bind(&now_str)
    .bind(STUCK_RUN_MINUTES as f64)
    .fetch_all(pool)
    .await?;

    let mut failed = 0usize;
    let mut failed_messages = Vec::new();
    for row in rows {
        let run_id: String = row.get("id");
        let conv_id: Option<String> = row.get("conversation_id");
        // Never kill a run that still owns a live cancellation token or lane slot
        // (e.g. a long-running routine whose event forwarder drops updates).
        if runtime.has_live_run(conv_id.as_deref(), &run_id).await {
            continue;
        }
        let Ok(current) = runtime.get_run(&run_id).await else {
            continue;
        };
        // Re-check after await so a run that entered waiting/aborted/terminal is left alone.
        if !matches!(current.state, RunState::Queued | RunState::Running) || current.abort_requested
        {
            continue;
        }
        let snapshot = runtime.mark_failed(&run_id, STUCK_RUN_ERROR).await?;
        if snapshot.state != RunState::Failed {
            continue;
        }
        failed += 1;
        if let Some(processes) = processes {
            processes.stop_run(&run_id, reason::DELEGATION_ENDED).await;
        }
        // Reconcile orphaned routine/goal runs (`conversation_id = 'routine:<message_id>'`),
        // which do not insert into `peer_inbox_runs`.
        if let Some(routine_msg_id) = conv_id.as_deref().and_then(|c| c.strip_prefix("routine:")) {
            let linked_routine: Option<(Option<String>, String)> = sqlx::query_as(
                "SELECT loop_id, state FROM agent_messages WHERE id = ?1 AND state = 'processing'",
            )
            .bind(routine_msg_id)
            .fetch_optional(pool)
            .await?;
            if let Some((loop_id, _)) = linked_routine {
                if let Some(loop_id) = loop_id.as_deref() {
                    let _ = AgentLoopStore::finish_run_by_message_in(
                        &mut *pool.acquire().await?,
                        loop_id,
                        routine_msg_id,
                        "failed",
                        None,
                        Some(STUCK_RUN_ERROR),
                        now,
                    )
                    .await;
                }
                let _ = messages.mark_failed(routine_msg_id, STUCK_RUN_ERROR).await;
            }
            continue;
        }
        // Fail any linked still-processing teammate inbox message so existing recovery notifies Main.
        let linked: Option<(String, String)> = sqlx::query_as(
            "SELECT m.id, m.to_agent FROM peer_inbox_runs p \
             JOIN agent_messages m ON m.id = p.message_id \
             WHERE p.run_id = ?1 AND m.state = 'processing'",
        )
        .bind(&run_id)
        .fetch_optional(pool)
        .await?;
        if let Some((message_id, bot_id)) = linked {
            let _ = messages.mark_failed(&message_id, STUCK_RUN_ERROR).await;
            failed_messages.push(StalledRunFailure {
                message_id,
                bot_id,
                reason: STUCK_RUN_ERROR.to_owned(),
            });
        }
    }
    Ok((failed, failed_messages))
}

async fn reconcile_stalled_tasks(
    pool: &SqlitePool,
    messages: &AgentMessageStore,
    now: DateTime<Utc>,
) -> Result<(usize, usize)> {
    let now_str = now.to_rfc3339();
    // Run candidate discovery and mutation inside a single IMMEDIATE transaction to avoid TOCTOU.
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;

    let paused_bots: HashSet<String> = sqlx::query_scalar(
        "SELECT item_id FROM auto_pause WHERE item_kind='agent' AND paused_at IS NOT NULL",
    )
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .collect();
    let eligible_bots: HashSet<String> =
        sqlx::query_scalar("SELECT id FROM bots WHERE is_main = 1 OR inbox_enabled = 1")
            .fetch_all(&mut *tx)
            .await?
            .into_iter()
            .collect();

    let rows = sqlx::query(
        r#"
        SELECT t.id, t.title, t.assigned_agent, t.last_message_id, t.origin_group_id,
               COALESCE(n.nudge_count, 0) AS nudge_count,
               n.next_nudge_at
        FROM bot_tasks t
        JOIN bots b ON b.id = t.assigned_agent
        LEFT JOIN task_stall_nudges n ON n.task_id = t.id
        WHERE t.status = 'in_progress'
          AND t.assigned_agent IS NOT NULL
          AND t.assigned_agent <> ''
          AND julianday(t.updated_at) <= julianday(?1) - (?2 / 24.0)
          AND NOT EXISTS (
              SELECT 1 FROM task_waits w
              WHERE w.task_id = t.id AND w.state IN ('waiting', 'overdue')
          )
          -- A group goes on with its own parts.
          AND NOT EXISTS (
              SELECT 1 FROM group_parts p JOIN group_rounds g ON g.id = p.round_id
              WHERE p.task_id = t.id AND g.state IN ('open', 'pausing', 'paused')
          )
          AND NOT EXISTS (
              SELECT 1 FROM runtime_runs r
              WHERE (r.source = 'agent:' || t.assigned_agent
                     OR r.source LIKE 'subagent:%'
                     OR (b.is_main = 1 AND (r.source IS NULL OR r.source = 'recovery')))
                AND r.state NOT IN ('completed', 'failed', 'aborted')
          )
          AND NOT EXISTS (
              SELECT 1 FROM agent_messages m
              WHERE (m.id = t.last_message_id OR m.to_agent = t.assigned_agent)
                AND m.state IN ('pending', 'processing')
          )
        ORDER BY t.updated_at ASC
        LIMIT 50
        "#,
    )
    .bind(&now_str)
    .bind(STALL_TASK_HOURS as f64)
    .fetch_all(&mut *tx)
    .await?;

    let mut nudged = 0usize;
    let mut escalated = 0usize;

    for row in rows {
        let task_id: String = row.get("id");
        let title: String = row.get("title");
        let assigned: String = row.get("assigned_agent");
        let last_message_id: Option<String> = row.get("last_message_id");
        let origin_group_id: Option<String> = row.get("origin_group_id");
        let nudge_count: i64 = row.get("nudge_count");
        let next_nudge_at: Option<String> = row.get("next_nudge_at");

        if !eligible_bots.contains(&assigned) || paused_bots.contains(&assigned) {
            continue;
        }
        let cooldown_elapsed = next_nudge_at
            .as_deref()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .is_none_or(|t| t.with_timezone(&Utc) <= now);
        if !cooldown_elapsed {
            continue;
        }

        if nudge_count >= MAX_STALL_NUDGES {
            let changed = sqlx::query(
                "UPDATE bot_tasks SET status = 'needs_you', updated_at = ?2 \
                 WHERE id = ?1 AND status = 'in_progress'",
            )
            .bind(&task_id)
            .bind(&now_str)
            .execute(&mut *tx)
            .await?
            .rows_affected();
            if changed > 0 {
                sqlx::query(
                    "INSERT INTO bot_task_notes(id, task_id, author, body, created_at) \
                     VALUES (?1, ?2, 'system', ?3, ?4)",
                )
                .bind(Uuid::new_v4().to_string())
                .bind(&task_id)
                .bind(format!(
                    "Task stayed in_progress with no active run or wait after {MAX_STALL_NUDGES} automatic recovery wakes. Moving to needs_you for review."
                ))
                .bind(&now_str)
                .execute(&mut *tx)
                .await?;
                escalated += 1;
            }
            continue;
        }

        // Preserve full origin provenance (outside_sources, mission, root run/chat, artifacts),
        // matching `task_waits::tick`.
        let prev_msg = match last_message_id.as_deref() {
            Some(prev_id) => sqlx::query(
                "SELECT to_agent, root_chat_conversation_id, mission_id, root_run_id, \
                 outside_sources_json, artifact_refs_json \
                 FROM agent_messages WHERE id = ?1",
            )
            .bind(prev_id)
            .fetch_optional(&mut *tx)
            .await?
            .filter(|r| r.get::<String, _>("to_agent") == assigned),
            None => None,
        };
        let root_chat = origin_group_id
            .as_deref()
            .map(|g| crate::groups::wakes::conversation_id(g, &assigned))
            .or_else(|| {
                prev_msg
                    .as_ref()
                    .and_then(|r| r.get::<Option<String>, _>("root_chat_conversation_id"))
            });
        let mission_id = prev_msg
            .as_ref()
            .and_then(|r| r.get::<Option<String>, _>("mission_id"));
        let root_run_id = prev_msg
            .as_ref()
            .and_then(|r| r.get::<Option<String>, _>("root_run_id"));
        let outside_sources: Vec<String> = prev_msg
            .as_ref()
            .and_then(|r| r.get::<Option<String>, _>("outside_sources_json"))
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        let artifact_refs: Vec<String> = prev_msg
            .as_ref()
            .and_then(|r| r.get::<Option<String>, _>("artifact_refs_json"))
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();

        let next_count = nudge_count + 1;
        let next_eligible = (now + Duration::hours(nudge_cooldown_hours(next_count))).to_rfc3339();
        sqlx::query(
            "INSERT INTO task_stall_nudges(task_id, nudge_count, last_nudged_at, next_nudge_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?3) \
             ON CONFLICT(task_id) DO UPDATE SET \
                 nudge_count = excluded.nudge_count, \
                 last_nudged_at = excluded.last_nudged_at, \
                 next_nudge_at = excluded.next_nudge_at, \
                 updated_at = excluded.updated_at",
        )
        .bind(&task_id)
        .bind(next_count)
        .bind(&now_str)
        .bind(&next_eligible)
        .execute(&mut *tx)
        .await?;

        let body = format!(
            "Board task `{task_id}` (\"{title}\") has been `in_progress` for over {STALL_TASK_HOURS}h with no active run or wait (recovery wake {next_count}/{MAX_STALL_NUDGES}). \
             Continue it, arm a `wait_for` dependency, mark it `completed`, or move it to `needs_you` with a clear question."
        );
        let wake = insert_structured(
            &mut tx,
            SendMessageOptions {
                from: BOARD_SENDER.into(),
                to: assigned,
                content: body,
                kind: Some("handoff".into()),
                root_chat_conversation_id: root_chat,
                mission_id,
                root_run_id,
                outside_sources,
                artifact_refs,
                ..Default::default()
            },
        )
        .await?;
        // Link `last_message_id` for `board_context` / `settle_board_task` without altering `updated_at`
        // so stall timing and bounded nudge accounting remain accurate.
        sqlx::query("UPDATE bot_tasks SET last_message_id = ?2 WHERE id = ?1")
            .bind(&task_id)
            .bind(&wake.id)
            .execute(&mut *tx)
            .await?;
        nudged += 1;
    }

    tx.commit().await?;
    if nudged > 0 {
        messages.notify_pending();
    }
    Ok((nudged, escalated))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{AssistantRunParams, RunOriginMetadata};
    use std::sync::Arc;

    #[tokio::test]
    async fn stuck_run_watchdog_skips_waiting_aborted_and_live_and_fails_orphaned() {
        let pool = rushdino_common::test_db::memory_pool().await.unwrap();
        let runtime = AgentRuntime::new(Arc::new(pool.clone()));
        let inbox = AgentMessageStore::new(Arc::new(pool.clone()));
        let now = Utc::now();
        let stale = (now - Duration::minutes(STUCK_RUN_MINUTES + 5)).to_rfc3339();

        fn make_run<'a>(id: &'a str, conv_id: &'a str, source: &'a str) -> AssistantRunParams<'a> {
            AssistantRunParams {
                session_id: conv_id,
                conversation_id: conv_id,
                title: id,
                input_text: "hi",
                provider: "mock",
                model: "mock",
                fallback_profile_id: None,
                origin: RunOriginMetadata {
                    source: Some(source.into()),
                },
                parent_session_id: None,
                parent_run_id: None,
                selected_skills: &[],
            }
        }

        for (id, conv, src) in [
            ("waiting", "c1", "agent:builder"),
            ("awaiting_input", "c1", "agent:builder"),
            ("aborted", "c1", "agent:builder"),
            ("live", "c1", "agent:builder"),
            ("orphaned", "c1", "agent:builder"),
            ("orphaned_routine", "routine:m-routine", "routine"),
        ] {
            runtime
                .insert_assistant_run(id, make_run(id, conv, src))
                .await
                .unwrap();
        }
        sqlx::query("UPDATE runtime_runs SET state='waiting', updated_at=? WHERE id='waiting'")
            .bind(&stale)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "UPDATE runtime_runs SET state='awaiting_input', updated_at=? WHERE id='awaiting_input'",
        )
        .bind(&stale)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "UPDATE runtime_runs SET state='running', abort_requested=1, updated_at=? WHERE id='aborted'",
        )
        .bind(&stale)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("UPDATE runtime_runs SET state='running', updated_at=? WHERE id='live'")
            .bind(&stale)
            .execute(&pool)
            .await
            .unwrap();
        let _live_token = runtime.cancellation_token("live").await;
        sqlx::query(
            "UPDATE runtime_runs SET state='running', updated_at=? WHERE id IN ('orphaned', 'orphaned_routine')",
        )
        .bind(&stale)
        .execute(&pool)
        .await
        .unwrap();

        sqlx::query(
            "INSERT INTO agent_messages(id, queue_key, from_agent, to_agent, content, state, kind, created_at) \
             VALUES ('m-orphan', 'builder', 'main', 'builder', 'work', 'processing', 'request', ?)",
        )
        .bind(&stale)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO peer_inbox_runs(message_id, run_id) VALUES ('m-orphan', 'orphaned')",
        )
        .execute(&pool)
        .await
        .unwrap();

        // Seed orphaned routine run (no `peer_inbox_runs` row).
        sqlx::query(
            "INSERT INTO agent_loops(id, agent_id, name, prompt, interval_secs, enabled, created_at, updated_at) \
             VALUES ('loop-1', 'builder', 'Routine', 'do work', 3600, 1, ?, ?)",
        )
        .bind(&stale)
        .bind(&stale)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO agent_messages(id, queue_key, from_agent, to_agent, content, state, kind, loop_id, created_at) \
             VALUES ('m-routine', 'builder', 'loop', 'builder', 'routine work', 'processing', 'request', 'loop-1', ?)",
        )
        .bind(&stale)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO agent_loop_runs(id, loop_id, agent_id, message_id, status, started_at) \
             VALUES ('lr-1', 'loop-1', 'builder', 'm-routine', 'dispatched', ?)",
        )
        .bind(&stale)
        .execute(&pool)
        .await
        .unwrap();

        let report = reconcile_runtime_and_tasks(&pool, &inbox, Some(&runtime), None, now)
            .await
            .unwrap();
        assert_eq!(report.failed_runs, 2);
        assert_eq!(report.failed_messages.len(), 1);
        assert_eq!(report.failed_messages[0].message_id, "m-orphan");

        let waiting_state: String =
            sqlx::query_scalar("SELECT state FROM runtime_runs WHERE id='waiting'")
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
            sqlx::query_scalar("SELECT state FROM agent_messages WHERE id='m-orphan'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(msg_state, "failed");
        let routine_msg_state: String =
            sqlx::query_scalar("SELECT state FROM agent_messages WHERE id='m-routine'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(routine_msg_state, "failed");
        let loop_run_status: String =
            sqlx::query_scalar("SELECT status FROM agent_loop_runs WHERE id='lr-1'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(loop_run_status, "failed");
    }

    #[tokio::test]
    async fn stalled_task_nudges_preserve_provenance_are_bounded_and_escalate() {
        let pool = rushdino_common::test_db::memory_pool().await.unwrap();
        let inbox = AgentMessageStore::new(Arc::new(pool.clone()));
        let now = Utc::now();
        let old = (now - Duration::hours(STALL_TASK_HOURS + 1)).to_rfc3339();

        let worker_id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO bots(id, slug, display_name, description, system_prompt, inbox_enabled, is_main, created_at) \
             VALUES (?, 'worker', 'Worker', 'w', 'sys', 1, 0, ?)",
        )
        .bind(&worker_id)
        .bind(&old)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO agent_messages(id, queue_key, from_agent, to_agent, content, state, kind, \
             mission_id, root_run_id, root_chat_conversation_id, outside_sources_json, artifact_refs_json, created_at) \
             VALUES ('m-prev', ?, 'main', ?, 'orig', 'processed', 'handoff', \
             'mis-1', 'run-1', 'channel-tg-1', '[\"channel:tg-1\"]', '[\"docs/a.md\"]', ?)",
        )
        .bind(&worker_id)
        .bind(&worker_id)
        .bind(&old)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO bot_tasks(id, title, assigned_agent, status, last_message_id, created_at, updated_at) \
             VALUES ('t1', 'Ship feature', ?, 'in_progress', 'm-prev', ?, ?)",
        )
        .bind(&worker_id)
        .bind(&old)
        .bind(&old)
        .execute(&pool)
        .await
        .unwrap();
        // Task with an active wait must be ignored.
        sqlx::query(
            "INSERT INTO bot_tasks(id, title, assigned_agent, status, created_at, updated_at) \
             VALUES ('t-wait', 'Waiting task', ?, 'in_progress', ?, ?)",
        )
        .bind(&worker_id)
        .bind(&old)
        .bind(&old)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO task_waits(task_id, owner, waiting_for, reason, state, created_at) \
             VALUES ('t-wait', ?, 'other', 'blocked', 'overdue', ?)",
        )
        .bind(&worker_id)
        .bind(&old)
        .execute(&pool)
        .await
        .unwrap();

        // Nudge 1 preserves sender, kind, provenance, and links last_message_id without changing updated_at.
        let r1 = reconcile_runtime_and_tasks(&pool, &inbox, None, None, now)
            .await
            .unwrap();
        assert_eq!(r1.nudged_tasks, 1);
        assert_eq!(r1.escalated_tasks, 0);

        let linked_id: String =
            sqlx::query_scalar("SELECT last_message_id FROM bot_tasks WHERE id='t1'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_ne!(linked_id, "m-prev");
        let wake = inbox.get(&linked_id).await.unwrap().unwrap();
        assert_eq!(wake.from_agent, BOARD_SENDER);
        assert_eq!(wake.kind, "handoff");
        assert_eq!(wake.mission_id.as_deref(), Some("mis-1"));
        assert_eq!(wake.root_run_id.as_deref(), Some("run-1"));
        assert_eq!(
            wake.root_chat_conversation_id.as_deref(),
            Some("channel-tg-1")
        );
        assert_eq!(wake.outside_sources, vec!["channel:tg-1".to_owned()]);
        assert_eq!(wake.artifact_refs, vec!["docs/a.md".to_owned()]);

        // Active pending wake prevents further nudges even after cooldown.
        let r_pending =
            reconcile_runtime_and_tasks(&pool, &inbox, None, None, now + Duration::hours(10))
                .await
                .unwrap();
        assert_eq!(r_pending.nudged_tasks, 0);
        assert_eq!(r_pending.escalated_tasks, 0);

        // Complete wake #1, simulate updated_at churn — nudge_count must remain 1.
        inbox.mark_processed(&linked_id).await.unwrap();
        let churn = (now + Duration::hours(3)).to_rfc3339();
        sqlx::query("UPDATE bot_tasks SET updated_at=? WHERE id='t1'")
            .bind(&churn)
            .execute(&pool)
            .await
            .unwrap();
        let count_after_churn: i64 =
            sqlx::query_scalar("SELECT nudge_count FROM task_stall_nudges WHERE task_id='t1'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(count_after_churn, 1);

        // After churn + 6h stall again -> Nudge 2.
        let t2 = now + Duration::hours(3 + STALL_TASK_HOURS + 1);
        let r2 = reconcile_runtime_and_tasks(&pool, &inbox, None, None, t2)
            .await
            .unwrap();
        assert_eq!(r2.nudged_tasks, 1);
        assert_eq!(r2.escalated_tasks, 0);
        let wake2_id: String =
            sqlx::query_scalar("SELECT last_message_id FROM bot_tasks WHERE id='t1'")
                .fetch_one(&pool)
                .await
                .unwrap();
        inbox.mark_processed(&wake2_id).await.unwrap();

        // After Nudge 2 cooldown -> escalates to needs_you and trigger clears nudge row.
        let t3 = t2 + Duration::hours(5);
        let r3 = reconcile_runtime_and_tasks(&pool, &inbox, None, None, t3)
            .await
            .unwrap();
        assert_eq!(r3.nudged_tasks, 0);
        assert_eq!(r3.escalated_tasks, 1);

        let status: String = sqlx::query_scalar("SELECT status FROM bot_tasks WHERE id='t1'")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(status, "needs_you");
        let remaining: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM task_stall_nudges WHERE task_id='t1'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(remaining, 0);
    }

    #[tokio::test]
    async fn active_main_run_with_null_source_suppresses_stall_nudge() {
        let pool = rushdino_common::test_db::memory_pool().await.unwrap();
        let runtime = AgentRuntime::new(Arc::new(pool.clone()));
        let inbox = AgentMessageStore::new(Arc::new(pool.clone()));
        let now = Utc::now();
        let old = (now - Duration::hours(STALL_TASK_HOURS + 1)).to_rfc3339();

        let main_id: String = sqlx::query_scalar("SELECT id FROM bots WHERE is_main = 1")
            .fetch_one(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO bot_tasks(id, title, assigned_agent, status, created_at, updated_at) \
             VALUES ('t-main', 'Main work', ?, 'in_progress', ?, ?)",
        )
        .bind(&main_id)
        .bind(&old)
        .bind(&old)
        .execute(&pool)
        .await
        .unwrap();

        // Active normal Main turn (`runtime_runs.source IS NULL`) must suppress the nudge.
        runtime
            .insert_assistant_run(
                "main-run",
                crate::runtime::AssistantRunParams {
                    session_id: "desktop",
                    conversation_id: "desktop",
                    title: "Main turn",
                    input_text: "hi",
                    provider: "mock",
                    model: "mock",
                    fallback_profile_id: None,
                    origin: crate::runtime::RunOriginMetadata { source: None },
                    parent_session_id: None,
                    parent_run_id: None,
                    selected_skills: &[],
                },
            )
            .await
            .unwrap();
        runtime.mark_running("main-run", "active").await.unwrap();

        let report = reconcile_runtime_and_tasks(&pool, &inbox, Some(&runtime), None, now)
            .await
            .unwrap();
        assert_eq!(report.nudged_tasks, 0);
        assert_eq!(report.escalated_tasks, 0);

        // Once the Main run finishes, the stalled task becomes eligible for a nudge.
        runtime.mark_completed("main-run", "done").await.unwrap();
        let report_after = reconcile_runtime_and_tasks(&pool, &inbox, Some(&runtime), None, now)
            .await
            .unwrap();
        assert_eq!(report_after.nudged_tasks, 1);
    }
}
