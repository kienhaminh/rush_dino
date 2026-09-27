//! Persisted executions. The server is the only writer: intent before the
//! Supervisor spawns, then launch, stop requests, session input, output,
//! exit and cleanup observations.
use std::{path::Path, sync::Arc};

use base64::{engine::general_purpose::STANDARD, Engine};
use rushdino_common::commands::{CommandError, ErrorCode};
use serde_json::{json, Value};
use sqlx::{sqlite::SqliteRow, Row, SqlitePool};

use crate::commands::tasks::{now, MAY_ACT};

pub(crate) const TERMINAL: [&str; 5] = ["succeeded", "failed", "expired", "cancelled", "unknown"];
const OBSERVED: [&str; 2] = ["running", "cancel_requested"];
const PAGE_MAX: u64 = 16 * 1024;
const PAGE_DEFAULT: u64 = 8 * 1024;

pub(crate) struct Intent<'a> {
    pub id: &'a str,
    pub task_id: &'a str,
    pub invocation_id: &'a str,
    pub request_id: &'a str,
    pub workspace_id: &'a str,
    pub argv: &'a [String],
    pub cwd: &'a str,
    pub env_names: Vec<&'a str>,
    pub timeout_ms: u64,
    pub deadline_at: &'a str,
    pub output_max: u64,
    pub session_id: Option<&'a str>,
    pub script: Option<&'a super::ScriptIntent>,
}

/// One session input, committed before it is sent.
pub(crate) struct PendingInput {
    pub sequence: i64,
    pub data: Vec<u8>,
    pub sha256: String,
    pub close: bool,
}

/// What the Supervisor last reported for a domain.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Observation {
    pub state: &'static str,
    pub exit: Option<(Option<i64>, Option<i64>)>,
    pub stop_reason: Option<String>,
    pub cleanup: Option<String>,
    pub stop: Option<Value>,
    pub stdout_bytes: i64,
    pub stderr_bytes: i64,
    pub truncated: bool,
    pub input_closed: bool,
    /// Why a domain ended while no Supervisor observed it.
    pub ended: Option<String>,
}

/// The terminal state a confirmed stop settles to, by its reason.
fn stopped(reason: Option<&str>) -> &'static str {
    match reason {
        Some("deadline") => "expired",
        Some("output_limit" | "journal_failure" | "host_lost") => "failed",
        _ => "cancelled",
    }
}

impl Observation {
    /// Maps a Supervisor status reply onto execution state.
    pub fn from_status(status: &Value) -> Self {
        let phase = status["receipt"]["phase"].as_str().unwrap_or_default();
        let exit = status["rootExit"].as_object().map(|e| {
            (
                e.get("code").and_then(Value::as_i64),
                e.get("signal").and_then(Value::as_i64),
            )
        });
        let cleanup = status["cleanup"].as_str().map(str::to_owned);
        let stop_reason = status["stopReason"].as_str().map(str::to_owned);
        let state = match phase {
            "running" => "running",
            "stopping" => "cancel_requested",
            "launch_failed" => "failed",
            "exited" => match exit {
                Some((Some(0), None)) => "succeeded",
                _ => "failed",
            },
            "stopped" if cleanup.as_deref() != Some("confirmed_stopped") => "unknown",
            "stopped" => stopped(stop_reason.as_deref()),
            _ => "unknown",
        };
        let ended = (phase == "lost")
            .then(|| status["stop"]["ended"].as_str().map(str::to_owned))
            .flatten();
        Self {
            state,
            exit,
            stop_reason,
            cleanup,
            stop: Some(status["stop"].clone()).filter(|s| !s.is_null()),
            stdout_bytes: status["stdoutBytes"].as_i64().unwrap_or(0),
            stderr_bytes: status["stderrBytes"].as_i64().unwrap_or(0),
            truncated: status["truncated"] == true,
            input_closed: status["session"]["closed"] == true,
            ended,
        }
    }
}

pub struct ExecutionStore {
    pool: Arc<SqlitePool>,
    pub(crate) boot: String,
    changes: tokio::sync::watch::Sender<u64>,
}

fn store_error(error: sqlx::Error) -> CommandError {
    tracing::error!(%error, "execution persistence failed");
    CommandError::new(
        ErrorCode::ExecutionFailed,
        "execution persistence is unavailable",
    )
}

fn not_found(id: &str) -> CommandError {
    CommandError::new(
        ErrorCode::NotFound,
        "no execution with this id is visible to the task",
    )
    .with_details(json!({"executionId": id}))
}

impl ExecutionStore {
    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self {
            pool,
            boot: uuid::Uuid::new_v4().to_string(),
            changes: tokio::sync::watch::Sender::new(0),
        }
    }

    pub(crate) fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    /// Commits the intent unless an earlier execution of the task may still
    /// act after it settled or, for a process, the task holds `max_active`
    /// processes; both counts and the insert share one transaction. A script
    /// worker holds no process slot.
    pub(crate) async fn admit_intent(
        &self,
        intent: &Intent<'_>,
        max_active: u32,
    ) -> Result<(), CommandError> {
        let now = now();
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(store_error)?;
        let held = sqlx::query(&format!(
            "SELECT COALESCE(SUM(e.kind = 'process' AND e.state IN ('queued', 'running', 'cancel_requested')), 0) AS active, \
             COALESCE(SUM(e.state NOT IN ('queued', 'running', 'cancel_requested') AND {MAY_ACT}), 0) AS unconfirmed \
             FROM command_executions e WHERE e.task_id = ?"
        ))
        .bind(intent.task_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(store_error)?;
        let (active, unconfirmed): (i64, i64) = (held.get("active"), held.get("unconfirmed"));
        if unconfirmed > 0 {
            return Err(CommandError::new(
                ErrorCode::LimitExceeded,
                "an earlier process of this task may still be running; nothing more launches until its cleanup is confirmed",
            )
            .with_details(json!({"taskId": intent.task_id, "limit": "cleanup_unconfirmed", "unconfirmed": unconfirmed})));
        }
        if intent.script.is_none() && active >= i64::from(max_active) {
            return Err(CommandError::new(
                ErrorCode::LimitExceeded,
                "the task already holds its maximum of active processes; a slot frees once a process is confirmed stopped",
            )
            .with_details(json!({"taskId": intent.task_id, "limit": "active_processes", "max": max_active, "active": active})));
        }
        sqlx::query(
            "INSERT INTO command_executions (id, task_id, invocation_id, request_id, kind, state, \
             workspace_id, argv, cwd, env_names, timeout_ms, deadline_at, output_max_bytes, server_boot, \
             mode, session_id, created_at, updated_at) \
             VALUES (?, ?, ?, ?, ?, 'queued', ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(intent.id)
        .bind(intent.task_id)
        .bind(intent.invocation_id)
        .bind(intent.request_id)
        .bind(if intent.script.is_some() {
            "script"
        } else {
            "process"
        })
        .bind(intent.workspace_id)
        .bind(serde_json::to_string(intent.argv).unwrap_or_default())
        .bind(intent.cwd)
        .bind(serde_json::to_string(&intent.env_names).unwrap_or_default())
        .bind(i64::try_from(intent.timeout_ms).unwrap_or(i64::MAX))
        .bind(intent.deadline_at)
        .bind(i64::try_from(intent.output_max).unwrap_or(i64::MAX))
        .bind(&self.boot)
        .bind(if intent.session_id.is_some() {
            "session"
        } else {
            "oneshot"
        })
        .bind(intent.session_id)
        .bind(&now)
        .bind(&now)
        .execute(&mut *tx)
        .await
        .map_err(store_error)?;
        if let Some(script) = intent.script {
            sqlx::query(
                "INSERT INTO command_scripts (execution_id, task_id, source_artifact_id, source_sha256, \
                 input_artifact_id, limits) VALUES (?, ?, ?, ?, ?, ?)",
            )
            .bind(intent.id)
            .bind(intent.task_id)
            .bind(&script.source_artifact_id)
            .bind(&script.source_sha256)
            .bind(&script.input_artifact_id)
            .bind(script.limits.to_string())
            .execute(&mut *tx)
            .await
            .map_err(store_error)?;
        }
        tx.commit().await.map_err(store_error)
    }

    /// Records the Supervisor's launch receipt; a stop requested meanwhile
    /// stays requested. Returns the resulting state.
    pub(crate) async fn record_launch(
        &self,
        id: &str,
        receipt: &Value,
        helper_sha256: &str,
    ) -> Result<String, CommandError> {
        let launch = &receipt["launch"];
        let launched = launch["outcome"] == "launched";
        let state: Option<String> = sqlx::query_scalar(
            "UPDATE command_executions SET \
             state = CASE WHEN NOT ? THEN 'failed' WHEN state = 'cancel_requested' THEN state ELSE 'running' END, \
             version = version + 1, domain_id = ?, supervisor_boot = ?, policy_sha256 = ?, grant_sha256 = ?, \
             helper_sha256 = ?, launch = ?, \
             cleanup = CASE WHEN ? THEN cleanup ELSE 'confirmed_stopped' END, \
             settled_at = CASE WHEN ? THEN settled_at ELSE ? END, updated_at = ? \
             WHERE id = ? AND state IN ('queued', 'cancel_requested') RETURNING state",
        )
        .bind(launched)
        .bind(receipt["domain"].as_str())
        .bind(receipt["boot"].as_str())
        .bind(receipt["policySha256"].as_str())
        .bind(receipt["grantSha256"].as_str())
        .bind(helper_sha256)
        .bind(launch.to_string())
        .bind(launched)
        .bind(launched)
        .bind(now())
        .bind(now())
        .bind(id)
        .fetch_optional(self.pool.as_ref())
        .await
        .map_err(store_error)?;
        self.changed();
        Ok(state.unwrap_or_else(|| "unknown".to_owned()))
    }

    /// Settles an execution whose launch was refused or cannot be confirmed.
    pub(crate) async fn record_outcome(&self, id: &str, state: &str, launch: &Value) {
        let now = now();
        if let Err(error) = sqlx::query(
            "UPDATE command_executions SET state = ?, version = version + 1, launch = ?, settled_at = ?, \
             updated_at = ? WHERE id = ? AND state IN ('queued', 'running', 'cancel_requested')",
        )
        .bind(state)
        .bind(launch.to_string())
        .bind(&now)
        .bind(&now)
        .bind(id)
        .execute(self.pool.as_ref())
        .await
        {
            tracing::error!(%error, id, "execution outcome was not recorded");
        }
        self.changed();
    }

    /// Applies an observation and returns the stored state and stop
    /// reason. A requested stop stays requested until the Supervisor reports
    /// a terminal phase; the version moves only with the state.
    pub(crate) async fn observe(
        &self,
        id: &str,
        seen: &Observation,
    ) -> Result<(String, Option<String>), sqlx::Error> {
        let row = sqlx::query("SELECT state, stop_reason FROM command_executions WHERE id = ?")
            .bind(id)
            .fetch_one(self.pool.as_ref())
            .await?;
        let current: String = row.get("state");
        let reason: Option<String> = row.get("stop_reason");
        if !OBSERVED.contains(&current.as_str()) {
            return Ok((current, reason));
        }
        let terminal = TERMINAL.contains(&seen.state);
        let next = if !terminal && current == "cancel_requested" {
            "cancel_requested"
        } else {
            seen.state
        };
        let cleanup = match (terminal, next) {
            (true, _) => seen.cleanup.clone(),
            (false, "cancel_requested") => Some("stopping".to_owned()),
            _ => None,
        };
        let now = now();
        let changed = sqlx::query(
            "UPDATE command_executions SET version = version + (state != ?1), state = ?1, exit_code = ?2, \
             exit_signal = ?3, stop_reason = COALESCE(?4, stop_reason), cleanup = ?5, \
             stop_evidence = COALESCE(?6, stop_evidence), stdout_bytes = ?7, stderr_bytes = ?8, \
             output_truncated = ?9, input_closed = MAX(input_closed, ?10), \
             stop_requested_at = CASE WHEN ?1 = 'cancel_requested' THEN COALESCE(stop_requested_at, ?12) \
             ELSE stop_requested_at END, \
             settled_at = CASE WHEN ?11 THEN ?12 ELSE settled_at END, updated_at = ?12 \
             WHERE id = ?13 AND state = ?14 AND (state != ?1 OR stdout_bytes != ?7 OR stderr_bytes != ?8 \
             OR output_truncated != ?9 OR input_closed < ?10 OR cleanup IS NOT ?5)",
        )
        .bind(next)
        .bind(seen.exit.and_then(|e| e.0))
        .bind(seen.exit.and_then(|e| e.1))
        .bind(&seen.stop_reason)
        .bind(&cleanup)
        .bind(seen.stop.as_ref().map(Value::to_string))
        .bind(seen.stdout_bytes)
        .bind(seen.stderr_bytes)
        .bind(seen.truncated)
        .bind(seen.input_closed)
        .bind(terminal)
        .bind(&now)
        .bind(id)
        .bind(&current)
        .execute(self.pool.as_ref())
        .await?
        .rows_affected();
        if changed > 0 {
            self.changed();
        }
        Ok((next.to_owned(), seen.stop_reason.clone().or(reason)))
    }

    /// Requests a stop: no further input, and the next observation keeps
    /// the execution stopping until the Supervisor confirms. Returns
    /// whether this call made the request.
    pub(crate) async fn fence(
        &self,
        id: &str,
        reason: &str,
        detail: Option<&str>,
    ) -> Result<bool, CommandError> {
        let now = now();
        let fenced = sqlx::query(
            "UPDATE command_executions SET state = 'cancel_requested', version = version + 1, \
             stop_reason = ?, stop_detail = ?, stop_requested_at = ?, cleanup = 'stopping', updated_at = ? \
             WHERE id = ? AND state IN ('queued', 'running')",
        )
        .bind(reason)
        .bind(detail)
        .bind(&now)
        .bind(&now)
        .bind(id)
        .execute(self.pool.as_ref())
        .await
        .map_err(store_error)?
        .rows_affected();
        if fenced > 0 {
            self.changed();
        }
        Ok(fenced > 0)
    }

    /// Stop requests for every live execution of a task.
    pub(crate) async fn fence_task(
        &self,
        task_id: &str,
        reason: &str,
    ) -> Result<Vec<String>, sqlx::Error> {
        let now = now();
        let ids: Vec<String> = sqlx::query_scalar(
            "UPDATE command_executions SET state = 'cancel_requested', version = version + 1, \
             stop_reason = ?, stop_requested_at = ?, cleanup = 'stopping', updated_at = ? \
             WHERE task_id = ? AND state IN ('queued', 'running') RETURNING id",
        )
        .bind(reason)
        .bind(&now)
        .bind(&now)
        .bind(task_id)
        .fetch_all(self.pool.as_ref())
        .await?;
        if !ids.is_empty() {
            self.changed();
        }
        Ok(ids)
    }

    /// Commits the next sequence for a session input.
    pub(crate) async fn reserve_input(
        &self,
        execution_id: &str,
        request_id: &str,
        data: &[u8],
        sha256: &str,
        close: bool,
    ) -> Result<i64, CommandError> {
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(store_error)?;
        let sequence: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(sequence), 0) + 1 FROM command_execution_inputs \
             WHERE execution_id = ? AND state != 'rejected'",
        )
        .bind(execution_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(store_error)?;
        sqlx::query(
            "INSERT INTO command_execution_inputs (execution_id, sequence, request_id, state, data, \
             sha256, close_input, created_at) VALUES (?, ?, ?, 'pending', ?, ?, ?, ?)",
        )
        .bind(execution_id)
        .bind(sequence)
        .bind(request_id)
        .bind(data)
        .bind(sha256)
        .bind(close)
        .bind(now())
        .execute(&mut *tx)
        .await
        .map_err(store_error)?;
        tx.commit().await.map_err(store_error)?;
        Ok(sequence)
    }

    /// Accepted input of a session so far: sequences and bytes not rejected.
    pub(crate) async fn input_totals(
        &self,
        execution_id: &str,
    ) -> Result<(i64, i64), CommandError> {
        let row = sqlx::query(
            "SELECT COUNT(*) AS inputs, COALESCE(SUM(length(data)), 0) AS bytes \
             FROM command_execution_inputs WHERE execution_id = ? AND state != 'rejected'",
        )
        .bind(execution_id)
        .fetch_one(self.pool.as_ref())
        .await
        .map_err(store_error)?;
        Ok((row.get("inputs"), row.get("bytes")))
    }

    /// Inputs committed but not yet acknowledged, in sequence order.
    pub(crate) async fn pending_inputs(
        &self,
        execution_id: &str,
    ) -> Result<Vec<PendingInput>, CommandError> {
        let rows = sqlx::query(
            "SELECT sequence, data, sha256, close_input FROM command_execution_inputs \
             WHERE execution_id = ? AND state = 'pending' ORDER BY sequence",
        )
        .bind(execution_id)
        .fetch_all(self.pool.as_ref())
        .await
        .map_err(store_error)?;
        Ok(rows
            .iter()
            .map(|row| PendingInput {
                sequence: row.get("sequence"),
                data: row.get("data"),
                sha256: row.get("sha256"),
                close: row.get("close_input"),
            })
            .collect())
    }

    /// Settles one input and refreshes the session counters.
    pub(crate) async fn settle_input(
        &self,
        execution_id: &str,
        sequence: i64,
        delivered: bool,
    ) -> Result<(), CommandError> {
        let now = now();
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(store_error)?;
        sqlx::query(
            "UPDATE command_execution_inputs SET state = ?, settled_at = ? \
             WHERE execution_id = ? AND sequence = ? AND state = 'pending'",
        )
        .bind(if delivered { "delivered" } else { "rejected" })
        .bind(&now)
        .bind(execution_id)
        .bind(sequence)
        .execute(&mut *tx)
        .await
        .map_err(store_error)?;
        sqlx::query(
            "UPDATE command_executions SET \
             input_sequence = (SELECT COALESCE(MAX(sequence), 0) FROM command_execution_inputs \
               WHERE execution_id = ?1 AND state = 'delivered'), \
             input_bytes = (SELECT COALESCE(SUM(length(data)), 0) FROM command_execution_inputs \
               WHERE execution_id = ?1 AND state = 'delivered'), \
             input_closed = MAX(input_closed, (SELECT COALESCE(MAX(close_input), 0) \
               FROM command_execution_inputs WHERE execution_id = ?1 AND state = 'delivered')), \
             updated_at = ?2 WHERE id = ?1",
        )
        .bind(execution_id)
        .bind(&now)
        .execute(&mut *tx)
        .await
        .map_err(store_error)?;
        tx.commit().await.map_err(store_error)
    }

    pub(crate) fn changed(&self) {
        self.changes.send_modify(|n| *n += 1);
    }

    pub(crate) fn subscribe(&self) -> tokio::sync::watch::Receiver<u64> {
        self.changes.subscribe()
    }

    /// The execution if `task_id` launched it; otherwise not found, with the
    /// same answer as for an absent ID.
    pub(crate) async fn owned(&self, id: &str, task_id: &str) -> Result<SqliteRow, CommandError> {
        sqlx::query("SELECT * FROM command_executions WHERE id = ? AND task_id = ?")
            .bind(id)
            .bind(task_id)
            .fetch_optional(self.pool.as_ref())
            .await
            .map_err(store_error)?
            .ok_or_else(|| not_found(id))
    }

    /// Executions a previous server left unsettled.
    pub(crate) async fn stale(&self) -> Result<Vec<Stale>, sqlx::Error> {
        let rows = sqlx::query(
            "SELECT id, task_id, request_id, invocation_id, kind = 'script' AS script, \
             launch IS NOT NULL AS launched, created_at FROM command_executions \
             WHERE state IN ('queued', 'running', 'cancel_requested') AND server_boot != ?",
        )
        .bind(&self.boot)
        .fetch_all(self.pool.as_ref())
        .await?;
        Ok(rows
            .iter()
            .map(|row| Stale {
                id: row.get("id"),
                task_id: row.get("task_id"),
                request_id: row.get("request_id"),
                invocation_id: row.get("invocation_id"),
                script: row.get("script"),
                launched: row.get("launched"),
                created_ms: chrono::DateTime::parse_from_rfc3339(
                    &row.get::<String, _>("created_at"),
                )
                .map_or(0, |at| at.timestamp_millis()),
            })
            .collect())
    }

    /// Settles an intent that never launched, as the Supervisor's intact
    /// journal proves; nothing of it can act.
    pub(crate) async fn record_not_launched(&self, id: &str, evidence: &Value) {
        let now = now();
        if let Err(error) = sqlx::query(
            "UPDATE command_executions SET state = 'failed', version = version + 1, launch = ?, \
             cleanup = 'confirmed_stopped', settled_at = ?, updated_at = ? \
             WHERE id = ? AND state IN ('queued', 'cancel_requested') AND launch IS NULL",
        )
        .bind(json!({"outcome": "not_launched", "evidence": evidence}).to_string())
        .bind(&now)
        .bind(&now)
        .bind(id)
        .execute(self.pool.as_ref())
        .await
        {
            tracing::error!(%error, id, "execution outcome was not recorded");
        }
        self.changed();
    }

    /// Settles an execution whose ownership cannot be verified: its effects
    /// are unknown and its members may still act.
    pub(crate) async fn record_unverifiable(&self, id: &str, reason: &str) {
        let now = now();
        if let Err(error) = sqlx::query(
            "UPDATE command_executions SET state = 'unknown', version = version + 1, \
             launch = json_set(COALESCE(launch, '{\"outcome\":\"unknown\"}'), '$.observation', ?), \
             cleanup = 'unconfirmed', settled_at = ?, updated_at = ? \
             WHERE id = ? AND state IN ('queued', 'running', 'cancel_requested')",
        )
        .bind(reason)
        .bind(&now)
        .bind(&now)
        .bind(id)
        .execute(self.pool.as_ref())
        .await
        {
            tracing::error!(%error, id, "execution outcome was not recorded");
        }
        self.changed();
    }

    /// Marks a task whose execution was interrupted; it continues only
    /// once nothing it launched can act and an agent resumes it.
    pub(crate) async fn interrupt(&self, task_id: &str) {
        if let Err(error) = sqlx::query(
            "UPDATE command_tasks SET interrupted_at = COALESCE(interrupted_at, ?), updated_at = ? \
             WHERE id = ?",
        )
        .bind(now())
        .bind(now())
        .bind(task_id)
        .execute(self.pool.as_ref())
        .await
        {
            tracing::error!(%error, task_id, "task interruption was not recorded");
        }
        self.changed();
    }

    /// The receipt of a launch whose reply a previous server lost: the
    /// execution it found, or its explicit failure or unknown outcome.
    pub(crate) async fn settle_recovered(&self, stale: &Stale, outcome: Recovered<'_>) {
        use rushdino_common::commands::{CommandResult, CommandStatus};
        let command = if stale.script {
            "exec.script"
        } else {
            "exec.process"
        };
        let mut receipt = CommandResult::failed(
            Some(command.into()),
            Some(1),
            Some(stale.request_id.clone()),
            CommandError::new(
                ErrorCode::ExecutionFailed,
                "the server stopped before this launch was acknowledged",
            )
            .with_details(json!({"executionId": stale.id, "state": "unknown"})),
        );
        match outcome {
            Recovered::Launched(state) => {
                receipt.error = None;
                receipt.status = CommandStatus::Accepted;
                receipt.data = json!({"executionId": stale.id, "state": state});
            }
            Recovered::NotLaunched => {
                receipt.error = Some(
                    CommandError::new(
                        ErrorCode::ExecutionFailed,
                        "the server stopped before this launch started; it never ran",
                    )
                    .with_details(json!({"executionId": stale.id, "state": "failed"})),
                );
            }
            Recovered::Unknown => receipt.status = CommandStatus::Unknown,
        }
        receipt.execution_id = Some(stale.id.clone());
        receipt.invocation_id = Some(stale.invocation_id.clone());
        if let Err(error) = sqlx::query(
            "UPDATE command_invocations SET state = 'settled', result = ?, settled_at = ? \
             WHERE task_id = ? AND request_id = ? AND result IS NULL",
        )
        .bind(serde_json::to_string(&receipt).unwrap_or_default())
        .bind(now())
        .bind(&stale.task_id)
        .bind(&stale.request_id)
        .execute(self.pool.as_ref())
        .await
        {
            tracing::error!(%error, id = stale.id, "recovered receipt was not recorded");
        }
    }
}

/// An execution a previous server left unsettled.
pub(crate) struct Stale {
    pub id: String,
    pub task_id: String,
    pub request_id: String,
    pub invocation_id: String,
    pub script: bool,
    pub launched: bool,
    pub created_ms: i64,
}

pub(crate) enum Recovered<'a> {
    Launched(&'a str),
    NotLaunched,
    Unknown,
}

/// One bounded page of a stream file, starting at `offset`.
pub(crate) fn page(path: &Path, offset: u64, max: Option<u64>) -> Result<Value, CommandError> {
    use std::io::{Read, Seek, SeekFrom};
    let max = max.unwrap_or(PAGE_DEFAULT).clamp(1, PAGE_MAX);
    let mut bytes = Vec::new();
    let size = match std::fs::File::open(path) {
        Ok(mut file) => {
            let size = file.metadata().map_or(0, |m| m.len());
            if offset > size {
                return Err(CommandError::invalid(format!(
                    "offset {offset} is beyond the stream's {size} bytes"
                )));
            }
            let _ = file.seek(SeekFrom::Start(offset));
            let _ = file.take(max.min(size - offset)).read_to_end(&mut bytes);
            size
        }
        Err(_) if offset == 0 => 0,
        Err(_) => {
            return Err(CommandError::invalid(
                "the stream has no bytes at this offset",
            ))
        }
    };
    let (content, encoding) = match String::from_utf8(bytes.clone()) {
        Ok(text) => (text, "utf8"),
        Err(_) => (STANDARD.encode(&bytes), "base64"),
    };
    Ok(json!({
        "offset": offset,
        "nextOffset": offset + bytes.len() as u64,
        "sizeBytes": size,
        "content": content,
        "contentEncoding": encoding,
    }))
}
