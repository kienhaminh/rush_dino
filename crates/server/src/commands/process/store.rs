//! Persisted executions. The server is the only writer: intent before the
//! Supervisor spawns, then launch, output, exit and cleanup observations.
use std::{path::Path, sync::Arc};

use base64::{engine::general_purpose::STANDARD, Engine};
use rushdino_common::commands::{CommandError, ErrorCode};
use serde_json::{json, Value};
use sqlx::{sqlite::SqliteRow, Row, SqlitePool};

use crate::commands::tasks::now;

pub(crate) const TERMINAL: [&str; 5] = ["succeeded", "failed", "expired", "cancelled", "unknown"];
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
}

/// What the Supervisor last reported for a domain.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Observation {
    pub state: &'static str,
    pub exit: Option<(Option<i64>, Option<i64>)>,
    pub stop_reason: Option<String>,
    pub cleanup: Option<String>,
    pub stdout_bytes: i64,
    pub stderr_bytes: i64,
    pub truncated: bool,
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
            "running" | "stopping" => "running",
            "launch_failed" => "failed",
            "exited" => match exit {
                Some((Some(0), None)) => "succeeded",
                _ => "failed",
            },
            "stopped" if cleanup.as_deref() != Some("confirmed_stopped") => "unknown",
            "stopped" => match stop_reason.as_deref() {
                Some("deadline") => "expired",
                Some("output_limit") => "failed",
                _ => "cancelled",
            },
            _ => "unknown",
        };
        Self {
            state,
            exit,
            stop_reason,
            cleanup,
            stdout_bytes: status["stdoutBytes"].as_i64().unwrap_or(0),
            stderr_bytes: status["stderrBytes"].as_i64().unwrap_or(0),
            truncated: status["truncated"] == true,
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

    pub(crate) async fn insert_intent(&self, intent: &Intent<'_>) -> Result<(), CommandError> {
        let now = now();
        sqlx::query(
            "INSERT INTO command_executions (id, task_id, invocation_id, request_id, kind, state, \
             workspace_id, argv, cwd, env_names, timeout_ms, deadline_at, output_max_bytes, server_boot, \
             created_at, updated_at) VALUES (?, ?, ?, ?, 'process', 'queued', ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(intent.id)
        .bind(intent.task_id)
        .bind(intent.invocation_id)
        .bind(intent.request_id)
        .bind(intent.workspace_id)
        .bind(serde_json::to_string(intent.argv).unwrap_or_default())
        .bind(intent.cwd)
        .bind(serde_json::to_string(&intent.env_names).unwrap_or_default())
        .bind(i64::try_from(intent.timeout_ms).unwrap_or(i64::MAX))
        .bind(intent.deadline_at)
        .bind(i64::try_from(intent.output_max).unwrap_or(i64::MAX))
        .bind(&self.boot)
        .bind(&now)
        .bind(&now)
        .execute(self.pool.as_ref())
        .await
        .map_err(store_error)?;
        Ok(())
    }

    /// Records the Supervisor's launch receipt.
    pub(crate) async fn record_launch(
        &self,
        id: &str,
        receipt: &Value,
        helper_sha256: &str,
    ) -> Result<(), CommandError> {
        let launch = &receipt["launch"];
        let state = if launch["outcome"] == "launched" {
            "running"
        } else {
            "failed"
        };
        sqlx::query(
            "UPDATE command_executions SET state = ?, version = version + 1, domain_id = ?, \
             supervisor_boot = ?, policy_sha256 = ?, grant_sha256 = ?, helper_sha256 = ?, launch = ?, \
             cleanup = CASE WHEN ? = 'failed' THEN 'confirmed_stopped' ELSE cleanup END, \
             settled_at = CASE WHEN ? = 'failed' THEN ? ELSE settled_at END, updated_at = ? \
             WHERE id = ? AND state = 'queued'",
        )
        .bind(state)
        .bind(receipt["domain"].as_str())
        .bind(receipt["boot"].as_str())
        .bind(receipt["policySha256"].as_str())
        .bind(receipt["grantSha256"].as_str())
        .bind(helper_sha256)
        .bind(launch.to_string())
        .bind(state)
        .bind(state)
        .bind(now())
        .bind(now())
        .bind(id)
        .execute(self.pool.as_ref())
        .await
        .map_err(store_error)?;
        self.changed();
        Ok(())
    }

    /// Settles an execution whose launch was refused or cannot be confirmed.
    pub(crate) async fn record_outcome(&self, id: &str, state: &str, launch: &Value) {
        let now = now();
        if let Err(error) = sqlx::query(
            "UPDATE command_executions SET state = ?, version = version + 1, launch = ?, settled_at = ?, \
             updated_at = ? WHERE id = ? AND state IN ('queued', 'running')",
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

    /// Applies an observation; the version moves only with the state.
    pub(crate) async fn observe(&self, id: &str, seen: &Observation) -> Result<(), sqlx::Error> {
        let now = now();
        let terminal = TERMINAL.contains(&seen.state);
        let changed = sqlx::query(
            "UPDATE command_executions SET version = version + (state != ?), state = ?, exit_code = ?, \
             exit_signal = ?, stop_reason = ?, cleanup = ?, stdout_bytes = ?, stderr_bytes = ?, \
             output_truncated = ?, settled_at = CASE WHEN ? THEN ? ELSE settled_at END, updated_at = ? \
             WHERE id = ? AND state = 'running' AND (state != ? OR stdout_bytes != ? OR stderr_bytes != ? \
             OR output_truncated != ?)",
        )
        .bind(seen.state)
        .bind(seen.state)
        .bind(seen.exit.and_then(|e| e.0))
        .bind(seen.exit.and_then(|e| e.1))
        .bind(&seen.stop_reason)
        .bind(&seen.cleanup)
        .bind(seen.stdout_bytes)
        .bind(seen.stderr_bytes)
        .bind(seen.truncated)
        .bind(terminal)
        .bind(&now)
        .bind(&now)
        .bind(id)
        .bind(seen.state)
        .bind(seen.stdout_bytes)
        .bind(seen.stderr_bytes)
        .bind(seen.truncated)
        .execute(self.pool.as_ref())
        .await?
        .rows_affected();
        if changed > 0 {
            self.changed();
        }
        Ok(())
    }

    fn changed(&self) {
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

    /// Executions a previous server left unsettled. Unlaunched intents
    /// become unknown; launched ones are handed back for observation.
    pub(crate) async fn reconcile(&self) -> Result<Vec<(String, String)>, sqlx::Error> {
        let stale = sqlx::query(
            "SELECT id, task_id, request_id, invocation_id, state, launch FROM command_executions \
             WHERE state IN ('queued', 'running') AND server_boot != ?",
        )
        .bind(&self.boot)
        .fetch_all(self.pool.as_ref())
        .await?;
        let mut resumed = Vec::new();
        for row in stale {
            let id: String = row.get("id");
            let task_id: String = row.get("task_id");
            let launched = row.get::<String, _>("state") == "running";
            if launched {
                resumed.push((id.clone(), task_id.clone()));
            } else {
                self.record_outcome(&id, "unknown", &json!({"outcome": "unknown", "reason": "server_restarted_before_launch_receipt"}))
                    .await;
            }
            let mut receipt = rushdino_common::commands::CommandResult::failed(
                Some("exec.process".into()),
                Some(1),
                Some(row.get("request_id")),
                CommandError::new(
                    ErrorCode::ExecutionFailed,
                    "the server stopped before this launch was acknowledged",
                )
                .with_details(json!({"executionId": id, "state": if launched { "running" } else { "unknown" }})),
            );
            receipt.status = if launched {
                receipt.error = None;
                receipt.data = json!({"executionId": id, "sessionId": null, "state": "running"});
                rushdino_common::commands::CommandStatus::Accepted
            } else {
                rushdino_common::commands::CommandStatus::Unknown
            };
            receipt.execution_id = Some(id.clone());
            receipt.invocation_id = Some(row.get("invocation_id"));
            sqlx::query(
                "UPDATE command_invocations SET state = 'settled', result = ?, settled_at = ? \
                 WHERE task_id = ? AND request_id = ? AND result IS NULL",
            )
            .bind(serde_json::to_string(&receipt).unwrap_or_default())
            .bind(now())
            .bind(&task_id)
            .bind(row.get::<String, _>("request_id"))
            .execute(self.pool.as_ref())
            .await?;
        }
        Ok(resumed)
    }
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
