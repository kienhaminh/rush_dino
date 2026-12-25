//! Deterministic crash watchdog: fails orphaned stuck `runtime_runs` (`queued` / `running`,
//! non-aborted, never `waiting`, no live in-process token or lane slot, stale >= 10 min), stops
//! their background processes, and marks linked `bot_messages` / `routine_runs` rows failed so
//! stalled lanes recover automatically.

use chrono::{DateTime, Utc};
use rushdino_common::Result;
use sqlx::{Row, SqlitePool};

use crate::{
    agent_loops::AgentLoopStore,
    agent_message_store::AgentMessageStore,
    background_processes::{reason, BackgroundProcesses},
    runtime::{AgentRuntime, RunState},
};

pub const STUCK_RUN_MINUTES: i64 = 10;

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
    pub failed_messages: Vec<StalledRunFailure>,
}

/// Fails orphaned stuck runs when both heartbeat and self-healing are enabled.
pub async fn reconcile_stuck_runs(
    pool: &SqlitePool,
    messages: &AgentMessageStore,
    runtime: &AgentRuntime,
    processes: Option<&BackgroundProcesses>,
    now: DateTime<Utc>,
) -> Result<ReconcileReport> {
    let settings: (bool, bool) =
        sqlx::query_as("SELECT enabled, self_heal_enabled FROM heartbeat_settings WHERE id = 1")
            .fetch_one(pool)
            .await?;
    if !settings.0 || !settings.1 {
        return Ok(ReconcileReport::default());
    }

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

    let mut report = ReconcileReport::default();
    for row in rows {
        let run_id: String = row.get("id");
        let conv_id: Option<String> = row.get("conversation_id");
        if runtime.has_live_run(conv_id.as_deref(), &run_id).await {
            continue;
        }
        let Ok(current) = runtime.get_run(&run_id).await else {
            continue;
        };
        if !matches!(current.state, RunState::Queued | RunState::Running) || current.abort_requested
        {
            continue;
        }
        let snapshot = runtime.mark_failed(&run_id, STUCK_RUN_ERROR).await?;
        if snapshot.state != RunState::Failed {
            continue;
        }
        report.failed_runs += 1;
        if let Some(processes) = processes {
            processes.stop_run(&run_id, reason::DELEGATION_ENDED).await;
        }
        if let Some(routine_msg_id) = conv_id.as_deref().and_then(|c| c.strip_prefix("routine:")) {
            let linked_routine: Option<(Option<String>, String)> = sqlx::query_as(
                "SELECT loop_id, state FROM bot_messages WHERE id = ?1 AND state = 'processing'",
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
        let linked: Option<(String, String)> = sqlx::query_as(
            "SELECT m.id, m.to_agent FROM peer_inbox_runs p \
             JOIN bot_messages m ON m.id = p.message_id \
             WHERE p.run_id = ?1 AND m.state = 'processing'",
        )
        .bind(&run_id)
        .fetch_optional(pool)
        .await?;
        if let Some((message_id, bot_id)) = linked {
            let _ = messages.mark_failed(&message_id, STUCK_RUN_ERROR).await;
            report.failed_messages.push(StalledRunFailure {
                message_id,
                bot_id,
                reason: STUCK_RUN_ERROR.to_owned(),
            });
        }
    }
    Ok(report)
}
