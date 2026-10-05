//! `execution.verify`: the task stops admitting work, its processes are
//! settled, every checked workspace is captured into an immutable snapshot
//! and a read-only copy, and the pinned checks run against that copy. Only
//! complete passing evidence on an unchanged target verifies the task.
mod checks_run;
mod recover;
mod settle;
mod snapshot;
mod view;

use std::{collections::BTreeMap, path::PathBuf, sync::Arc};

use async_trait::async_trait;
use rushdino_common::commands::{CommandError, ErrorCode};
use rushdino_security::workspace_fs::{digest, WorkspaceRoot};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;

use super::{
    files::fs_error,
    parse_arguments,
    tasks::{now, task_not_found, version_conflict, TaskBinding, ADMITTING},
    CommandHandler, CommandService, Invocation,
};
use snapshot::{manifest_sha, scan, Snapshot};

/// The runtime evaluator every deterministic result is attributed to.
pub(crate) const EVALUATOR: &str = "rushdino.execution.verify/1";

pub(super) fn store_error(error: impl std::fmt::Display) -> CommandError {
    tracing::error!(%error, "verification persistence failed");
    CommandError::new(
        ErrorCode::ExecutionFailed,
        "verification persistence is unavailable",
    )
}

/// Where read-only snapshot copies are built, outside every runtime home.
fn copies_root() -> PathBuf {
    std::env::temp_dir()
        .canonicalize()
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("rushdino-verify")
}

/// Why a verification did not verify, or `verified`.
pub(super) struct Outcome {
    pub(super) code: &'static str,
    pub(super) detail: Value,
}

impl Outcome {
    pub(super) fn new(code: &'static str, detail: Value) -> Self {
        Self { code, detail }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct VerifyArgs {
    execution_id: String,
    expected_version: i64,
}

/// `execution.verify`: accepts no verdict; the runtime runs the pinned
/// checks and decides.
pub(super) struct Verify;

#[async_trait]
impl CommandHandler for Verify {
    fn command_id(&self) -> &'static str {
        "execution.verify"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    fn needs_admission(&self) -> bool {
        false
    }

    fn execution_id(&self, data: &Value) -> Option<String> {
        data["executionId"].as_str().map(str::to_owned)
    }

    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError> {
        let args: VerifyArgs = parse_arguments(arguments)?;
        let task = call.task.ok_or_else(|| task_not_found("none"))?;
        if args.execution_id != task.task_id {
            return Err(CommandError::new(
                ErrorCode::NotFound,
                "executionId must name the calling task; only a task execution is verified",
            )
            .with_details(serde_json::json!({"executionId": args.execution_id})));
        }
        if call.runtime.kill_switch.engaged() {
            return Err(CommandError::new(
                ErrorCode::Halted,
                "the kill switch is engaged; nothing is verified until the operator releases it",
            ));
        }
        let (Some(invocation), Some(service)) = (call.invocation_id, call.processes.service())
        else {
            return Err(CommandError::new(
                ErrorCode::ExecutionFailed,
                "the verification was not recorded",
            ));
        };
        let started = service
            .begin_verification(task, call.request_id, invocation, args.expected_version)
            .await?;
        let id = started["verificationId"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        tokio::spawn(service.verify_task(task.clone(), id));
        Ok(started)
    }
}

impl CommandService {
    /// Runs one admitted verification to its settlement.
    pub(crate) async fn verify_task(self: Arc<Self>, task: TaskBinding, id: String) {
        let row = sqlx::query(
            "SELECT invocation_id, request_id, task_version, created_at FROM command_verifications WHERE id = ?",
        )
        .bind(&id)
        .fetch_one(self.tasks.pool())
        .await;
        let row = match row {
            Ok(row) => row,
            Err(error) => {
                tracing::error!(%error, id, "verification vanished before it ran");
                return;
            }
        };
        let invocation: String = row.get("invocation_id");
        let version: i64 = row.get("task_version");
        let mut snapshots = Vec::new();
        let outcome = match self.evaluate(&task, &id, &invocation, &mut snapshots).await {
            Ok(outcome) => outcome,
            Err(error) => Outcome::new(
                "incomplete",
                json!({"error": {"code": error.code, "message": error.message, "details": error.details}}),
            ),
        };
        let _ = std::fs::remove_dir_all(copies_root().join(&id));
        if let Err(error) = self
            .settle_verification(&task, &id, &row, version, &snapshots, outcome)
            .await
        {
            tracing::error!(error = %error.message, id, "verification was not settled");
        }
    }

    async fn evaluate(
        &self,
        task: &TaskBinding,
        id: &str,
        invocation: &str,
        snapshots: &mut Vec<Snapshot>,
    ) -> Result<Outcome, CommandError> {
        let pool = self.tasks.pool();
        if let Some(outcome) = self.settle_work(task, invocation).await? {
            return Ok(outcome);
        }
        let row = sqlx::query(
            "SELECT checks, checks_sha256, criteria_version FROM command_tasks WHERE id = ?",
        )
        .bind(&task.task_id)
        .fetch_one(pool)
        .await
        .map_err(store_error)?;
        let text: String = row.get("checks");
        let pinned: Option<String> = row.get("checks_sha256");
        let criteria_version: i64 = row.get("criteria_version");
        let checks: Vec<Value> = serde_json::from_str(&text).unwrap_or_default();
        let Some(pinned) = pinned.filter(|_| !checks.is_empty()) else {
            return Ok(Outcome::new(
                "no_checks",
                json!({"reason": "the task was admitted without deterministic checks"}),
            ));
        };
        if digest(text.as_bytes()) != pinned {
            return Ok(Outcome::new(
                "check_definition_changed",
                json!({"reason": "stored check definitions no longer match their pinned digest"}),
            ));
        }
        let semantic: Vec<&Value> = checks
            .iter()
            .filter(|c| c["evaluator"] == "semantic")
            .collect();
        if !semantic.is_empty() {
            for (seq, check) in semantic.iter().enumerate() {
                self.record_check(id, seq, check, criteria_version, "unavailable")
                    .await?;
            }
            return Ok(Outcome::new(
                "verification_unavailable",
                json!({"reason": "natural-language criteria need the independent Verifier, which is not delivered",
                    "checks": semantic.iter().map(|c| &c["id"]).collect::<Vec<_>>()}),
            ));
        }

        let mut workspaces: Vec<(String, Vec<String>)> = Vec::new();
        for check in &checks {
            let ws = check["workspaceId"].as_str().unwrap_or_default().to_owned();
            let outputs: Vec<String> = check["outputs"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|o| o.as_str().map(str::to_owned))
                .collect();
            match workspaces.iter_mut().find(|(w, _)| *w == ws) {
                Some((_, all)) => all.extend(outputs),
                None => workspaces.push((ws, outputs)),
            }
        }
        for (workspace_id, outputs) in workspaces {
            snapshots.push(
                self.capture(task, id, invocation, &workspace_id, outputs)
                    .await?,
            );
        }
        for check in &checks {
            let snapshot = snapshots
                .iter()
                .find(|s| check["workspaceId"] == s.workspace_id.as_str())
                .expect("captured");
            let manifest: BTreeMap<&str, &Value> = snapshot
                .entries
                .iter()
                .map(|e| (e["path"].as_str().unwrap_or_default(), &e["sha256"]))
                .collect();
            for file in check["pinned"].as_array().into_iter().flatten() {
                let path = file["path"].as_str().unwrap_or_default();
                if manifest.get(path) != Some(&&file["sha256"]) {
                    return Ok(Outcome::new(
                        "check_definition_changed",
                        json!({"checkId": check["id"], "path": path, "pinnedSha256": file["sha256"],
                            "snapshotSha256": manifest.get(path)}),
                    ));
                }
            }
        }

        let mut results = Vec::new();
        for (seq, check) in checks.iter().enumerate() {
            let snapshot = snapshots
                .iter()
                .find(|s| check["workspaceId"] == s.workspace_id.as_str())
                .expect("captured");
            let result = self
                .run_check(task, id, invocation, seq, check, criteria_version, snapshot)
                .await?;
            if result == "expired" {
                return Ok(Outcome::new(
                    "expired",
                    json!({"checkId": check["id"], "reason": "the task deadline passed while checking"}),
                ));
            }
            results.push((check["id"].clone(), result));
        }
        let mut after = Vec::new();
        for snapshot in snapshots.iter() {
            let protected = self.runtime.protected_dirs.clone();
            let source = snapshot.source.clone();
            let outputs = snapshot.outputs.clone();
            let now = tokio::task::spawn_blocking(move || {
                let root = WorkspaceRoot::open(&source, &protected).map_err(fs_error)?;
                scan(&root, &source, &outputs).map(|(_, entries)| manifest_sha(&entries))
            })
            .await
            .map_err(|_| store_error("rescan stopped"))?;
            let now = now.ok();
            after.push(json!({
                "workspaceId": snapshot.workspace_id,
                "manifestSha256": now,
                "unchanged": now.as_deref() == Some(snapshot.manifest_sha256.as_str()),
            }));
        }
        sqlx::query("UPDATE command_verifications SET target_after = ? WHERE id = ?")
            .bind(json!(after).to_string())
            .bind(id)
            .execute(pool)
            .await
            .map_err(store_error)?;
        let with = |r: &str| -> Vec<Value> {
            results
                .iter()
                .filter(|(_, result)| *result == r)
                .map(|(id, _)| id.clone())
                .collect()
        };
        let (failed, incomplete) = (with("failed"), with("incomplete"));
        Ok(if !failed.is_empty() {
            Outcome::new(
                "checks_failed",
                json!({"failed": failed, "incomplete": incomplete}),
            )
        } else if !incomplete.is_empty() {
            Outcome::new("incomplete", json!({"incomplete": incomplete}))
        } else if after.iter().any(|a| a["unchanged"] != true) {
            Outcome::new("target_changed", json!({"targetAfter": after}))
        } else {
            Outcome::new("verified", json!({}))
        })
    }

    /// Enters `verifying` at `expected` and starts the verification.
    pub(crate) async fn begin_verification(
        &self,
        task: &TaskBinding,
        request_id: &str,
        invocation: &str,
        expected: i64,
    ) -> Result<Value, CommandError> {
        let pool = self.tasks.pool();
        let mut tx = pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(store_error)?;
        let row = sqlx::query(
            "SELECT state, version, criteria_version, checks_sha256, interrupted_at FROM command_tasks \
             WHERE id = ?",
        )
        .bind(&task.task_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(store_error)?;
        let state: String = row.get("state");
        let current: i64 = row.get("version");
        if !ADMITTING.contains(&state.as_str()) {
            return Err(super::tasks::inactive(&task.task_id, &state));
        }
        if row.get::<Option<String>, _>("interrupted_at").is_some() {
            drop(tx);
            self.tasks.check_continuable(&task.task_id).await?;
            return Err(super::tasks::inactive(&task.task_id, "awaiting_agent"));
        }
        if current != expected {
            return Err(version_conflict(&task.task_id, &state, current));
        }
        let version = current + 1;
        sqlx::query(
            "UPDATE command_tasks SET state = 'verifying', version = ?, updated_at = ? \
             WHERE id = ? AND version = ?",
        )
        .bind(version)
        .bind(now())
        .bind(&task.task_id)
        .bind(current)
        .execute(&mut *tx)
        .await
        .map_err(store_error)?;
        let id = format!("ver_{}", uuid::Uuid::new_v4().simple());
        sqlx::query(
            "INSERT INTO command_verifications (id, task_id, request_id, invocation_id, task_version, \
             criteria_version, checks_sha256, state, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, 'running', ?)",
        )
        .bind(&id)
        .bind(&task.task_id)
        .bind(request_id)
        .bind(invocation)
        .bind(version)
        .bind(row.get::<i64, _>("criteria_version"))
        .bind(row.get::<Option<String>, _>("checks_sha256"))
        .bind(now())
        .execute(&mut *tx)
        .await
        .map_err(store_error)?;
        tx.commit().await.map_err(store_error)?;
        Ok(json!({
            "executionId": task.task_id,
            "taskId": task.task_id,
            "verificationId": id,
            "state": "verifying",
            "version": version,
            "checksSha256": row.get::<Option<String>, _>("checks_sha256"),
        }))
    }
}
