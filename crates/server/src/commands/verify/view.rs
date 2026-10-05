//! The read model of one verification and its check results.

use rushdino_common::commands::CommandError;
use serde_json::{json, Value};
use sqlx::Row;

use super::{store_error, EVALUATOR};
use crate::commands::CommandService;

impl CommandService {
    /// One verification with its bound check results.
    pub(crate) async fn verification_view(&self, id: &str) -> Result<Value, CommandError> {
        let pool = self.tasks.pool();
        let row = sqlx::query("SELECT * FROM command_verifications WHERE id = ?")
            .bind(id)
            .fetch_one(pool)
            .await
            .map_err(store_error)?;
        let checks = sqlx::query(
            "SELECT * FROM command_verification_checks WHERE verification_id = ? ORDER BY seq",
        )
        .bind(id)
        .fetch_all(pool)
        .await
        .map_err(store_error)?;
        let parse = |text: Option<String>| -> Value {
            text.and_then(|t| serde_json::from_str(&t).ok())
                .unwrap_or(Value::Null)
        };
        let checks: Vec<Value> = checks
            .iter()
            .map(|c| {
                json!({
                    "checkId": c.get::<String, _>("check_id"),
                    "criterion": c.get::<String, _>("criterion"),
                    "evaluator": c.get::<String, _>("evaluator"),
                    "evaluatorIdentity": (c.get::<String, _>("evaluator") == "deterministic").then_some(EVALUATOR),
                    "criteriaVersion": c.get::<i64, _>("criteria_version"),
                    "commandSha256": c.get::<Option<String>, _>("command_sha256"),
                    "workspaceId": c.get::<Option<String>, _>("workspace_id"),
                    "snapshotId": c.get::<Option<String>, _>("snapshot_id"),
                    "snapshotSha256": c.get::<Option<String>, _>("snapshot_sha256"),
                    "executionId": c.get::<Option<String>, _>("execution_id"),
                    "invocationId": c.get::<Option<String>, _>("invocation_id"),
                    "result": c.get::<String, _>("result"),
                    "exitCode": c.get::<Option<i64>, _>("exit_code"),
                    "detail": parse(c.get("detail")),
                    "evidenceArtifactId": c.get::<Option<String>, _>("evidence_artifact_id"),
                    "startedAt": c.get::<String, _>("started_at"),
                    "finishedAt": c.get::<Option<String>, _>("finished_at"),
                })
            })
            .collect();
        Ok(json!({
            "verificationId": id,
            "requestId": row.get::<String, _>("request_id"),
            "invocationId": row.get::<String, _>("invocation_id"),
            "state": row.get::<String, _>("state"),
            "outcome": row.get::<Option<String>, _>("outcome"),
            "taskState": row.get::<Option<String>, _>("task_state"),
            "taskVersion": row.get::<i64, _>("task_version"),
            "criteriaVersion": row.get::<i64, _>("criteria_version"),
            "checksSha256": row.get::<Option<String>, _>("checks_sha256"),
            "snapshots": parse(row.get("snapshots")),
            "targetAfter": parse(row.get("target_after")),
            "checks": checks,
            "detail": parse(row.get("detail")),
            "receipt": parse(row.get("receipt")),
            "receiptSha256": row.get::<Option<String>, _>("receipt_sha256"),
            "receiptArtifactId": row.get::<Option<String>, _>("receipt_artifact_id"),
            "createdAt": row.get::<String, _>("created_at"),
            "settledAt": row.get::<Option<String>, _>("settled_at"),
        }))
    }
}
