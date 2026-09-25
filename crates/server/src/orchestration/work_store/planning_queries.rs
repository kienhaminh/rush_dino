//! Owner-scoped public reads of planning attempts and admitted revisions.
use super::{decode, StoreError, WorkStore};
use serde_json::{json, Value};
use sqlx::Row;

impl WorkStore {
    /// Attempt history and current revision summary for the Work snapshot.
    /// Requested and effective model stay separate; a missing effective model is unknown.
    pub async fn planning_view(&self, owner: &str, work: &str) -> Result<Value, StoreError> {
        let rows = sqlx::query("SELECT a.attempt_id,a.ordinal,a.repair_of,a.state,a.outcome_code,a.diagnostics_json,a.connection_id,a.requested_model,a.effective_model,a.synthetic,a.token_limit,a.input_digest,a.proposal_digest,a.revision_id,a.created_at,a.updated_at,i.state AS launch_state,i.process_id IS NOT NULL AS process_recorded FROM orchestration_planning_attempts a JOIN orchestration_invocations i ON i.invocation_id=a.attempt_id WHERE a.owner_id=? AND a.work_id=? ORDER BY a.ordinal")
            .bind(owner).bind(work).fetch_all(&self.pool).await?;
        let attempts = rows
            .into_iter()
            .map(|r| {
                let effective: Option<String> = r.try_get("effective_model")?;
                Ok(json!({
                    "attemptId": r.try_get::<String, _>("attempt_id")?,
                    "role": "planner",
                    "ordinal": r.try_get::<i64, _>("ordinal")?,
                    "repairOf": r.try_get::<Option<String>, _>("repair_of")?,
                    "state": r.try_get::<String, _>("state")?,
                    "launchState": r.try_get::<String, _>("launch_state")?,
                    "processRecorded": r.try_get::<bool, _>("process_recorded")?,
                    "outcomeCode": r.try_get::<Option<String>, _>("outcome_code")?,
                    "diagnostics": r.try_get::<Option<String>, _>("diagnostics_json")?
                        .map(|d| decode::<Value>(d, "planning diagnostics")).transpose()?
                        .unwrap_or_else(|| json!([])),
                    "connectionId": r.try_get::<String, _>("connection_id")?,
                    "requestedModel": r.try_get::<Option<String>, _>("requested_model")?,
                    "effectiveModelKnown": effective.is_some(),
                    "effectiveModel": effective,
                    "synthetic": r.try_get::<bool, _>("synthetic")?,
                    "tokenLimit": r.try_get::<i64, _>("token_limit")?,
                    "inputDigest": r.try_get::<String, _>("input_digest")?,
                    "proposalDigest": r.try_get::<Option<String>, _>("proposal_digest")?,
                    "revisionId": r.try_get::<Option<String>, _>("revision_id")?,
                    "createdAt": r.try_get::<String, _>("created_at")?,
                    "updatedAt": r.try_get::<String, _>("updated_at")?,
                }))
            })
            .collect::<Result<Vec<_>, StoreError>>()?;
        let revision = self.current_revision(owner, work).await?.map(|mut r| {
            let nodes = r["plan"]["nodes"].as_array().map_or(0, Vec::len);
            if let Some(map) = r.as_object_mut() {
                map.remove("plan");
                map.remove("policySnapshot");
            }
            r["nodeCount"] = json!(nodes);
            r
        });
        Ok(json!({"attempts": attempts, "revision": revision}))
    }

    /// Full immutable revision currently referenced by the Work, if any.
    pub async fn current_revision(
        &self,
        owner: &str,
        work: &str,
    ) -> Result<Option<Value>, StoreError> {
        let row = sqlx::query("SELECT r.revision_id,r.ordinal,r.parent_revision_id,r.planner_attempt_id,r.plan_schema_version,r.plan_digest,r.plan_json,r.objective,r.criteria_json,r.policy_snapshot_json,r.requirement_digest,r.connection_id,r.requested_model,r.effective_model,r.synthetic,r.creation_reason,r.created_at,u.run_id,u.generation,u.state AS run_state FROM orchestration_works w JOIN orchestration_revisions r ON r.revision_id=w.revision_id LEFT JOIN orchestration_runs u ON u.revision_id=r.revision_id WHERE w.owner_id=? AND w.work_id=?")
            .bind(owner).bind(work).fetch_optional(&self.pool).await?;
        row.map(|r| {
            let effective: Option<String> = r.try_get("effective_model")?;
            Ok(json!({
                "revisionId": r.try_get::<String, _>("revision_id")?,
                "ordinal": r.try_get::<i64, _>("ordinal")?,
                "parentRevisionId": r.try_get::<Option<String>, _>("parent_revision_id")?,
                "plannerAttemptId": r.try_get::<String, _>("planner_attempt_id")?,
                "planSchemaVersion": r.try_get::<i64, _>("plan_schema_version")?,
                "planDigest": r.try_get::<String, _>("plan_digest")?,
                "plan": decode::<Value>(r.try_get("plan_json")?, "revision plan")?,
                "objective": r.try_get::<Option<String>, _>("objective")?,
                "criteria": decode::<Value>(r.try_get("criteria_json")?, "revision criteria")?,
                "policySnapshot": decode::<Value>(r.try_get("policy_snapshot_json")?, "revision policy")?,
                "requirementDigest": r.try_get::<String, _>("requirement_digest")?,
                "connectionId": r.try_get::<String, _>("connection_id")?,
                "requestedModel": r.try_get::<Option<String>, _>("requested_model")?,
                "effectiveModelKnown": effective.is_some(),
                "effectiveModel": effective,
                "synthetic": r.try_get::<bool, _>("synthetic")?,
                "creationReason": r.try_get::<String, _>("creation_reason")?,
                "createdAt": r.try_get::<String, _>("created_at")?,
                "run": {
                    "runId": r.try_get::<Option<String>, _>("run_id")?,
                    "generation": r.try_get::<Option<i64>, _>("generation")?,
                    "state": r.try_get::<Option<String>, _>("run_state")?,
                },
            }))
        })
        .transpose()
    }
}
