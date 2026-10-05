//! Runs the pinned deterministic checks in a snapshot copy and records each bound result.
use std::{collections::BTreeMap, path::PathBuf, time::Duration};

use rushdino_common::commands::CommandError;
use serde_json::{json, Value};
use sqlx::Row;

use super::{snapshot::Snapshot, store_error};
use crate::commands::{
    artifact_store::{Encoding, NewArtifact},
    checks::relative,
    process::{self, TERMINAL},
    tasks::{now, passed, TaskBinding},
    CommandService,
};

const EVIDENCE_OUTPUT: u64 = 16 * 1024;

impl CommandService {
    pub(super) async fn record_check(
        &self,
        id: &str,
        seq: usize,
        check: &Value,
        criteria_version: i64,
        result: &str,
    ) -> Result<(), CommandError> {
        sqlx::query(
            "INSERT INTO command_verification_checks (verification_id, check_id, seq, criterion, evaluator, \
             criteria_version, command_sha256, workspace_id, result, started_at, finished_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(check["id"].as_str())
        .bind(seq as i64)
        .bind(check["criterion"].as_str())
        .bind(check["evaluator"].as_str())
        .bind(criteria_version)
        .bind(check["commandSha256"].as_str())
        .bind(check["workspaceId"].as_str())
        .bind(result)
        .bind(now())
        .bind((result != "running").then(now))
        .execute(self.tasks.pool())
        .await
        .map_err(store_error)?;
        Ok(())
    }

    /// Runs one deterministic check in the snapshot copy and records its
    /// bound result: `passed`, `failed`, `incomplete` or `expired`.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn run_check(
        &self,
        task: &TaskBinding,
        id: &str,
        invocation: &str,
        seq: usize,
        check: &Value,
        criteria_version: i64,
        snapshot: &Snapshot,
    ) -> Result<&'static str, CommandError> {
        let check_id = check["id"].as_str().unwrap_or_default();
        self.record_check(id, seq, check, criteria_version, "running")
            .await?;
        let finish = |result: &'static str,
                      detail: Value,
                      exit: Option<i64>,
                      evidence: Option<String>| {
            let pool = self.tasks.pool();
            let snapshot_id = snapshot.snapshot_id.clone();
            let snapshot_sha = snapshot.manifest_sha256.clone();
            async move {
                sqlx::query(
                    "UPDATE command_verification_checks SET result = ?, detail = ?, exit_code = ?, \
                     evidence_artifact_id = ?, snapshot_id = ?, snapshot_sha256 = ?, finished_at = ? \
                     WHERE verification_id = ? AND check_id = ?",
                )
                .bind(result)
                .bind(detail.to_string())
                .bind(exit)
                .bind(evidence)
                .bind(snapshot_id)
                .bind(snapshot_sha)
                .bind(now())
                .bind(id)
                .bind(check_id)
                .execute(pool)
                .await
                .map_err(store_error)?;
                Ok::<_, CommandError>(result)
            }
        };
        let deadline: String =
            sqlx::query_scalar("SELECT deadline_at FROM command_tasks WHERE id = ?")
                .bind(&task.task_id)
                .fetch_one(self.tasks.pool())
                .await
                .map_err(store_error)?;
        if passed(&deadline) {
            return finish("incomplete", json!({"reason": "deadline"}), None, None)
                .await
                .map(|_| "expired");
        }
        if self.runtime.kill_switch.engaged() {
            return finish("incomplete", json!({"reason": "kill_switch"}), None, None).await;
        }
        let cwd = check["cwd"].as_str().unwrap_or_default();
        let cwd_path = if cwd.is_empty() {
            snapshot.copy.clone()
        } else {
            snapshot.copy.join(relative("cwd", cwd)?)
        };
        if !cwd_path.is_dir() {
            return finish(
                "failed",
                json!({"reason": "cwd_missing", "cwd": cwd}),
                None,
                None,
            )
            .await;
        }
        let outputs: Vec<PathBuf> = check["outputs"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|o| snapshot.copy.join(o))
            .collect();
        let env: BTreeMap<String, String> =
            serde_json::from_value(check["env"].clone()).unwrap_or_default();
        let argv: Vec<String> = serde_json::from_value(check["argv"].clone()).unwrap_or_default();
        let request_id = format!("{id}:{check_id}");
        let task_deadline = chrono::DateTime::parse_from_rfc3339(&deadline)
            .map(|d| d.with_timezone(&chrono::Utc))
            .unwrap_or_else(|_| chrono::Utc::now());
        let launched = self
            .processes
            .launch(
                task,
                invocation,
                (
                    &request_id,
                    check["commandSha256"].as_str().unwrap_or_default(),
                ),
                &snapshot.workspace_id,
                &process::Launch {
                    workspace: snapshot.copy.clone(),
                    cwd: cwd_path,
                    relative_cwd: cwd.to_owned(),
                    argv,
                    env,
                    timeout_ms: check["timeoutMs"].as_u64().unwrap_or(1),
                    session: false,
                    task_deadline,
                    script: None,
                    outputs: Some(outputs),
                },
            )
            .await;
        let execution = match launched {
            Ok(data) => data["executionId"].as_str().unwrap_or_default().to_owned(),
            Err(error) => {
                return finish(
                    "incomplete",
                    json!({"reason": "launch_failed", "code": error.code, "message": error.message}),
                    None,
                    None,
                )
                .await;
            }
        };
        sqlx::query(
            "UPDATE command_verification_checks SET execution_id = ?, invocation_id = ? \
             WHERE verification_id = ? AND check_id = ?",
        )
        .bind(&execution)
        .bind(invocation)
        .bind(id)
        .bind(check_id)
        .execute(self.tasks.pool())
        .await
        .map_err(store_error)?;
        let store = &self.processes.store;
        let mut changes = store.subscribe();
        let row = loop {
            let row = store.owned(&execution, &task.task_id).await?;
            if TERMINAL.contains(&row.get::<String, _>("state").as_str()) {
                break row;
            }
            let _ = tokio::time::timeout(Duration::from_secs(1), changes.changed()).await;
        };
        let snapshot_view = self
            .processes
            .describe(&row, (0, 0), Some(EVIDENCE_OUTPUT))
            .await?;
        let evidence = self
            .artifacts
            .put(NewArtifact {
                task,
                invocation_id: invocation,
                producer: "execution.verify",
                bytes: snapshot_view.to_string().into_bytes(),
                mime_type: "application/json",
                encoding: Encoding::Utf8,
                display_name: Some(&format!("check {check_id} evidence")),
            })
            .await
            .ok()
            .and_then(|stored| stored.row["artifactId"].as_str().map(str::to_owned));
        let state: String = row.get("state");
        let exit: Option<i64> = row.get("exit_code");
        let expected = check["expect"]["exitCode"].as_i64().unwrap_or(0);
        let detail = json!({"state": state, "stopReason": row.get::<Option<String>, _>("stop_reason"),
            "cleanup": row.get::<Option<String>, _>("cleanup")});
        let result = match (state.as_str(), exit) {
            ("expired", _) if passed(&deadline) => "expired",
            ("succeeded" | "failed", Some(code)) if code == expected => "passed",
            ("succeeded" | "failed", Some(_)) => "failed",
            _ => "incomplete",
        };
        let recorded = if result == "expired" {
            "incomplete"
        } else {
            result
        };
        finish(recorded, detail, exit, evidence).await?;
        Ok(result)
    }
}
