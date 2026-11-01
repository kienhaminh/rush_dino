//! Settles the task's work before capture and the verification once its checks ran.
use std::time::{Duration, Instant};

use rushdino_common::commands::{CommandError, Effect};
use serde_json::{json, Value};
use sqlx::Row;

use super::{snapshot::Snapshot, store_error, Outcome, EVALUATOR};
use crate::commands::{
    artifact::{Encoding, NewArtifact},
    process::reason,
    task::{now, passed, TaskBinding},
    CommandService,
};

const SETTLE_WAIT: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(100);

impl CommandService {
    /// The task's admitted invocations other than `invocation`, except
    /// observations, which change nothing a verification captures.
    pub(super) async fn unsettled_work(
        &self,
        task: &TaskBinding,
        invocation: &str,
    ) -> Result<Vec<Value>, CommandError> {
        let catalog = self.registry.catalog();
        let rows = sqlx::query(
            "SELECT invocation_id, request_id, command_id, principal, created_at \
             FROM command_invocations WHERE task_id = ? AND state = 'admitted' \
             AND invocation_id != ? ORDER BY created_at",
        )
        .bind(&task.task_id)
        .bind(invocation)
        .fetch_all(self.tasks.pool())
        .await
        .map_err(store_error)?;
        Ok(rows
            .iter()
            .filter(|row| {
                !catalog
                    .command(&row.get::<String, _>("command_id"))
                    .is_some_and(|contract| contract.effects == [Effect::Observation])
            })
            .map(|row| {
                json!({
                    "invocationId": row.get::<String, _>("invocation_id"),
                    "requestId": row.get::<String, _>("request_id"),
                    "commandId": row.get::<String, _>("command_id"),
                    "principal": row.get::<String, _>("principal"),
                    "admittedAt": row.get::<String, _>("created_at"),
                })
            })
            .collect())
    }

    /// Waits for admissions made before the freeze, then stops every live
    /// execution of the task and waits for confirmed stops.
    pub(super) async fn settle_work(
        &self,
        task: &TaskBinding,
        invocation: &str,
    ) -> Result<Option<Outcome>, CommandError> {
        let pool = self.tasks.pool();
        let started = Instant::now();
        loop {
            let unsettled = self.unsettled_work(task, invocation).await?;
            if unsettled.is_empty() {
                break;
            }
            if started.elapsed() > SETTLE_WAIT {
                return Ok(Some(Outcome::new(
                    "incomplete",
                    json!({"reason": "admitted_work_unsettled", "invocations": unsettled.len(),
                        "unsettled": unsettled}),
                )));
            }
            tokio::time::sleep(POLL).await;
        }
        self.processes
            .stop_task(&task.task_id, reason::VERIFICATION)
            .await;
        let started = Instant::now();
        loop {
            let unsettled: Vec<String> = sqlx::query_scalar(
                "SELECT id FROM command_executions WHERE task_id = ? AND (state IN ('queued', 'running', \
                 'cancel_requested') OR (state = 'unknown' AND COALESCE(cleanup, '') != 'confirmed_stopped'))",
            )
            .bind(&task.task_id)
            .fetch_all(pool)
            .await
            .map_err(store_error)?;
            if unsettled.is_empty() {
                return Ok(None);
            }
            if started.elapsed() > SETTLE_WAIT {
                return Ok(Some(Outcome::new(
                    "incomplete",
                    json!({"reason": "processes_unsettled", "executions": unsettled}),
                )));
            }
            tokio::time::sleep(POLL).await;
        }
    }

    pub(super) async fn settle_verification(
        &self,
        task: &TaskBinding,
        id: &str,
        row: &sqlx::sqlite::SqliteRow,
        version: i64,
        snapshots: &[Snapshot],
        outcome: Outcome,
    ) -> Result<(), CommandError> {
        let pool = self.tasks.pool();
        let settled_at = now();
        let mut receipt_text = None;
        let mut receipt_sha = None;
        let mut receipt_artifact = None;
        if outcome.code == "verified" {
            let view = self.verification_view(id).await?;
            let receipt = json!({
                "kind": "rushdino.verification-receipt/1",
                "verificationId": id,
                "taskId": task.task_id,
                "projectId": task.project_id,
                "requestId": row.get::<String, _>("request_id"),
                "invocationId": row.get::<String, _>("invocation_id"),
                "taskVersion": version,
                "criteriaVersion": view["criteriaVersion"],
                "checksSha256": view["checksSha256"],
                "evaluator": {
                    "kind": "deterministic",
                    "identity": EVALUATOR,
                    "backend": self.processes.backend.policy(),
                    "helperSha256": self.processes.backend.helper_sha256(),
                },
                "snapshots": snapshots.iter().map(Snapshot::view).collect::<Vec<_>>(),
                "checks": view["checks"],
                "targetAfter": view["targetAfter"],
                "startedAt": row.get::<String, _>("created_at"),
                "verifiedAt": settled_at,
            });
            let text = receipt.to_string();
            let stored = self
                .artifacts
                .put(NewArtifact {
                    task,
                    invocation_id: &row.get::<String, _>("invocation_id"),
                    producer: "execution.verify",
                    bytes: text.clone().into_bytes(),
                    mime_type: "application/json",
                    encoding: Encoding::Utf8,
                    display_name: Some("verification receipt"),
                })
                .await?;
            receipt_sha = Some(stored.sha256.clone());
            receipt_artifact = stored.row["artifactId"].as_str().map(str::to_owned);
            receipt_text = Some(text);
        }
        let mut tx = pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(store_error)?;
        let deadline: String =
            sqlx::query_scalar("SELECT deadline_at FROM command_tasks WHERE id = ?")
                .bind(&task.task_id)
                .fetch_one(&mut *tx)
                .await
                .map_err(store_error)?;
        let outcome = if passed(&deadline) && outcome.code != "expired" {
            Outcome::new(
                "expired",
                json!({"reason": "the task deadline passed", "was": outcome.code}),
            )
        } else {
            outcome
        };
        let next = match outcome.code {
            "verified" => "succeeded",
            "expired" => "expired",
            _ => "awaiting_agent",
        };
        let moved = sqlx::query(
            "UPDATE command_tasks SET state = ?, version = version + 1, updated_at = ? \
             WHERE id = ? AND state = 'verifying' AND version = ?",
        )
        .bind(next)
        .bind(&settled_at)
        .bind(&task.task_id)
        .bind(version)
        .execute(&mut *tx)
        .await
        .map_err(store_error)?
        .rows_affected()
            == 1;
        let current: String = sqlx::query_scalar("SELECT state FROM command_tasks WHERE id = ?")
            .bind(&task.task_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(store_error)?;
        let (state, code, detail) = if moved {
            let state = if outcome.code == "verified" {
                "passed"
            } else {
                "failed"
            };
            (state, outcome.code, outcome.detail)
        } else if current == "expired" {
            (
                "failed",
                "expired",
                json!({"reason": "the task deadline passed", "was": outcome.code}),
            )
        } else {
            (
                "failed",
                "task_changed",
                json!({"reason": "the task left verifying before the verification settled", "outcome": outcome.code}),
            )
        };
        let keep = state == "passed";
        sqlx::query(
            "UPDATE command_verification_checks SET result = 'incomplete', finished_at = ? \
             WHERE verification_id = ? AND result = 'running'",
        )
        .bind(&settled_at)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(store_error)?;
        sqlx::query(
            "UPDATE command_verifications SET state = ?, outcome = ?, task_state = ?, detail = ?, \
             receipt = ?, receipt_sha256 = ?, receipt_artifact_id = ?, settled_at = ? \
             WHERE id = ? AND state = 'running'",
        )
        .bind(state)
        .bind(code)
        .bind(&current)
        .bind(detail.to_string())
        .bind(receipt_text.filter(|_| keep))
        .bind(receipt_sha.filter(|_| keep))
        .bind(receipt_artifact.filter(|_| keep))
        .bind(&settled_at)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(store_error)?;
        tx.commit().await.map_err(store_error)?;
        if current == "expired" {
            self.processes
                .stop_task(&task.task_id, reason::DEADLINE)
                .await;
        }
        Ok(())
    }
}
