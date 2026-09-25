//! Record a planner result and apply its verdict in one transaction: settle the
//! ledger, CAS-admit an immutable revision or reject, and admit a bounded repair.
use super::{
    events, invocation_results::record_result_tx, now, planning_admission, stamp, NoLaunchProof,
    PlanningLaunch, ReservationSettlement, StoreError, WorkStore,
};
use rushdino_common::orchestration::{command_digest, PlanDiagnostic, PlanV1};
use serde_json::{json, Value};
use sqlx::{Row, Sqlite, Transaction};

/// Model output accounting reported by a launched planner (unknown stays None).
#[derive(Clone, Copy, Debug, Default)]
pub(in crate::orchestration) struct PlannerUsage {
    pub tokens: Option<u64>,
    pub cost_usd: Option<f64>,
}

pub(in crate::orchestration) enum PlanningVerdict {
    /// Positive evidence that no child was started; the reservation is released.
    NoLaunch {
        code: &'static str,
        proof: NoLaunchProof,
    },
    /// A child may have run or still own effects; holds stay and nothing retries.
    Unknown { code: &'static str },
    /// The owner stopped and reaped the whole tree for a fence; usage stays unknown and held.
    Stopped { code: &'static str },
    /// Known completed attempt without an admissible plan. Counts and may be repaired.
    Rejected {
        code: &'static str,
        plan_invalid: bool,
        diagnostics: Vec<PlanDiagnostic>,
        usage: PlannerUsage,
        effective_model: Option<String>,
        proposal_digest: Option<String>,
    },
    Valid {
        plan: Box<PlanV1>,
        digest: String,
        usage: PlannerUsage,
        effective_model: Option<String>,
    },
}

impl WorkStore {
    /// Returns the next committed repair launch, if the verdict admitted one.
    pub async fn finish_planning(
        &self,
        attempt_id: &str,
        result: &Value,
        verdict: PlanningVerdict,
        timeout_ms: u64,
    ) -> Result<Option<PlanningLaunch>, StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let attempt = sqlx::query("SELECT owner_id,work_id,ordinal,state,binding_id,base_revision_id,connection_id,context_fingerprint,requested_model FROM orchestration_planning_attempts WHERE attempt_id=?")
            .bind(attempt_id).fetch_optional(&mut *tx).await?.ok_or(StoreError::NotFound)?;
        if attempt.try_get::<String, _>("state")? != "pending" {
            return Err(StoreError::conflict("planning_attempt_finished"));
        }
        let owner: String = attempt.try_get("owner_id")?;
        let work: String = attempt.try_get("work_id")?;
        let (settlement, known, no_launch) = match &verdict {
            PlanningVerdict::NoLaunch { proof, .. } => (
                ReservationSettlement::NoLaunch { proof: *proof },
                true,
                true,
            ),
            PlanningVerdict::Unknown { .. } => (ReservationSettlement::Unknown, false, false),
            PlanningVerdict::Stopped { .. } => (
                ReservationSettlement::Finished {
                    actual_tokens: None,
                    actual_cost_usd: None,
                },
                true,
                false,
            ),
            PlanningVerdict::Rejected { usage, .. } | PlanningVerdict::Valid { usage, .. } => (
                ReservationSettlement::Finished {
                    actual_tokens: usage.tokens,
                    actual_cost_usd: usage.cost_usd,
                },
                true,
                false,
            ),
        };
        record_result_tx(&mut tx, attempt_id, result, settlement, known, no_launch).await?;
        let at = stamp(now());
        let next = match verdict {
            PlanningVerdict::Unknown { code } => {
                set_attempt(&mut tx, attempt_id, "unknown", code, None, None, None, None).await?;
                None
            }
            PlanningVerdict::Stopped { .. } => {
                set_attempt(
                    &mut tx,
                    attempt_id,
                    "failed",
                    "work_cancelled",
                    None,
                    None,
                    None,
                    None,
                )
                .await?;
                None
            }
            PlanningVerdict::NoLaunch { code, .. } => {
                set_attempt(
                    &mut tx,
                    attempt_id,
                    "no_launch",
                    code,
                    None,
                    None,
                    None,
                    None,
                )
                .await?;
                if is_current(&mut tx, &attempt).await? {
                    sqlx::query("UPDATE orchestration_works SET state='waiting_for_connection',reason=? WHERE owner_id=? AND work_id=?")
                        .bind(code).bind(&owner).bind(&work).execute(&mut *tx).await?;
                    events::bump_work(&mut tx, &owner, &work, "planning_not_launched",
                        &json!({"attemptId": attempt_id, "code": code, "state": "waiting_for_connection"}), &at).await?;
                }
                None
            }
            verdict if !is_current(&mut tx, &attempt).await? => {
                // A late proposal is archived for history but never applied to a newer Work.
                let digest = match &verdict {
                    PlanningVerdict::Valid { digest, .. } => Some(digest.clone()),
                    PlanningVerdict::Rejected {
                        proposal_digest, ..
                    } => proposal_digest.clone(),
                    _ => None,
                };
                set_attempt(
                    &mut tx,
                    attempt_id,
                    "plan_stale",
                    "stale_work_version",
                    None,
                    digest.as_deref(),
                    None,
                    None,
                )
                .await?;
                events::bump_work(
                    &mut tx,
                    &owner,
                    &work,
                    "planning_proposal_stale",
                    &json!({"attemptId": attempt_id, "proposalDigest": digest}),
                    &at,
                )
                .await?;
                None
            }
            PlanningVerdict::Valid {
                plan,
                digest,
                effective_model,
                ..
            } => {
                admit_revision(
                    &mut tx,
                    attempt_id,
                    &attempt,
                    &plan,
                    &digest,
                    effective_model.as_deref(),
                )
                .await?;
                None
            }
            PlanningVerdict::Rejected {
                code,
                plan_invalid,
                diagnostics,
                effective_model,
                proposal_digest,
                ..
            } => {
                let diagnostics = json!(diagnostics);
                let state = if plan_invalid {
                    "plan_rejected"
                } else {
                    "failed"
                };
                set_attempt(
                    &mut tx,
                    attempt_id,
                    state,
                    code,
                    Some(&diagnostics),
                    proposal_digest.as_deref(),
                    effective_model.as_deref(),
                    None,
                )
                .await?;
                events::bump_work(
                    &mut tx,
                    &owner,
                    &work,
                    "planning_attempt_rejected",
                    &json!({"attemptId": attempt_id, "code": code, "diagnostics": diagnostics}),
                    &at,
                )
                .await?;
                repair(
                    &mut tx,
                    &owner,
                    &work,
                    attempt_id,
                    &attempt,
                    &diagnostics,
                    timeout_ms,
                )
                .await?
            }
        };
        tx.commit().await?;
        Ok(next)
    }
}

/// The attempt may change the Work only while it is the Work's latest planning
/// attempt, the Work is still planning and its revision pointer is unchanged.
async fn is_current(
    tx: &mut Transaction<'_, Sqlite>,
    attempt: &sqlx::sqlite::SqliteRow,
) -> Result<bool, StoreError> {
    let owner: String = attempt.try_get("owner_id")?;
    let work: String = attempt.try_get("work_id")?;
    let base: Option<String> = attempt.try_get("base_revision_id")?;
    let ordinal: i64 = attempt.try_get("ordinal")?;
    let (state, revision): (String, Option<String>) = sqlx::query_as(
        "SELECT state,revision_id FROM orchestration_works WHERE owner_id=? AND work_id=?",
    )
    .bind(&owner)
    .bind(&work)
    .fetch_one(&mut **tx)
    .await?;
    let latest: i64 = sqlx::query_scalar(
        "SELECT MAX(ordinal) FROM orchestration_planning_attempts WHERE owner_id=? AND work_id=?",
    )
    .bind(&owner)
    .bind(&work)
    .fetch_one(&mut **tx)
    .await?;
    Ok(state == "planning" && revision == base && latest == ordinal)
}

#[allow(clippy::too_many_arguments)]
async fn set_attempt(
    tx: &mut Transaction<'_, Sqlite>,
    attempt_id: &str,
    state: &str,
    code: &str,
    diagnostics: Option<&Value>,
    proposal_digest: Option<&str>,
    effective_model: Option<&str>,
    revision_id: Option<&str>,
) -> Result<(), StoreError> {
    sqlx::query("UPDATE orchestration_planning_attempts SET state=?,outcome_code=?,diagnostics_json=?,proposal_digest=?,effective_model=?,revision_id=?,updated_at=? WHERE attempt_id=? AND state='pending'")
        .bind(state).bind(code).bind(diagnostics.map(Value::to_string)).bind(proposal_digest)
        .bind(effective_model).bind(revision_id).bind(stamp(now())).bind(attempt_id)
        .execute(&mut **tx).await?;
    Ok(())
}

async fn admit_revision(
    tx: &mut Transaction<'_, Sqlite>,
    attempt_id: &str,
    attempt: &sqlx::sqlite::SqliteRow,
    plan: &PlanV1,
    digest: &str,
    effective_model: Option<&str>,
) -> Result<(), StoreError> {
    let owner: String = attempt.try_get("owner_id")?;
    let work: String = attempt.try_get("work_id")?;
    let base: Option<String> = attempt.try_get("base_revision_id")?;
    let binding_id: String = attempt.try_get("binding_id")?;
    let row = sqlx::query("SELECT request,objective,criteria_json,policy_snapshot_json FROM orchestration_works WHERE owner_id=? AND work_id=?")
        .bind(&owner).bind(&work).fetch_one(&mut **tx).await?;
    let request: String = row.try_get("request")?;
    let objective: Option<String> = row.try_get("objective")?;
    let criteria: String = row.try_get("criteria_json")?;
    let policy: String = row.try_get("policy_snapshot_json")?;
    let requirement_digest = command_digest(
        "requirement_v1",
        &json!({"request": request, "objective": objective, "criteria": criteria, "policy": policy}),
    )
    .map_err(|_| StoreError::invalid("invalid_requirement"))?;
    let evidence: String = sqlx::query_scalar(
        "SELECT evidence_ids_json FROM orchestration_work_bindings WHERE binding_id=?",
    )
    .bind(&binding_id)
    .fetch_one(&mut **tx)
    .await?;
    let count = |table: &'static str| {
        format!("SELECT COUNT(*)+1 FROM {table} WHERE owner_id=? AND work_id=?")
    };
    let ordinal: i64 = sqlx::query_scalar(&count("orchestration_revisions"))
        .bind(&owner)
        .bind(&work)
        .fetch_one(&mut **tx)
        .await?;
    let generation: i64 = sqlx::query_scalar(&count("orchestration_runs"))
        .bind(&owner)
        .bind(&work)
        .fetch_one(&mut **tx)
        .await?;
    let revision_id = format!("rev_{}", uuid::Uuid::new_v4());
    let run_id = format!("run_{}", uuid::Uuid::new_v4());
    let plan_json = serde_json::to_string(plan).map_err(|_| StoreError::invalid("invalid_plan"))?;
    let at = stamp(now());
    sqlx::query("INSERT INTO orchestration_revisions(revision_id,owner_id,work_id,ordinal,parent_revision_id,planner_attempt_id,plan_schema_version,plan_digest,plan_json,request,objective,criteria_json,policy_snapshot_json,requirement_digest,connection_id,context_fingerprint,evidence_ids_json,requested_model,effective_model,synthetic,creation_reason,created_at) VALUES(?,?,?,?,?,?,1,?,?,?,?,?,?,?,?,?,?,?,?,1,'initial_plan',?)")
        .bind(&revision_id).bind(&owner).bind(&work).bind(ordinal).bind(&base).bind(attempt_id)
        .bind(digest).bind(plan_json).bind(&request).bind(&objective).bind(&criteria).bind(&policy)
        .bind(&requirement_digest).bind(attempt.try_get::<String, _>("connection_id")?)
        .bind(attempt.try_get::<String, _>("context_fingerprint")?).bind(evidence)
        .bind(attempt.try_get::<Option<String>, _>("requested_model")?).bind(effective_model).bind(&at)
        .execute(&mut **tx).await?;
    sqlx::query("INSERT INTO orchestration_runs(run_id,owner_id,work_id,revision_id,generation,state,created_at,updated_at) VALUES(?,?,?,?,?,'scheduled',?,?)")
        .bind(&run_id).bind(&owner).bind(&work).bind(&revision_id).bind(generation).bind(&at).bind(&at)
        .execute(&mut **tx).await?;
    set_attempt(
        tx,
        attempt_id,
        "plan_admitted",
        "plan_admitted",
        None,
        Some(digest),
        effective_model,
        Some(&revision_id),
    )
    .await?;
    // No coder is launched in this slice: the Run stays scheduled with the Work queued.
    sqlx::query("UPDATE orchestration_works SET revision_id=?,run_id=?,state='queued',reason='run_scheduled' WHERE owner_id=? AND work_id=?")
        .bind(&revision_id).bind(&run_id).bind(&owner).bind(&work).execute(&mut **tx).await?;
    events::bump_work(
        tx,
        &owner,
        &work,
        "revision_admitted",
        &json!({"revisionId": revision_id, "ordinal": ordinal, "plannerAttemptId": attempt_id,
            "planDigest": digest, "requirementDigest": requirement_digest, "synthetic": true}),
        &at,
    )
    .await?;
    events::bump_work(
        tx,
        &owner,
        &work,
        "run_scheduled",
        &json!({"runId": run_id, "revisionId": revision_id, "generation": generation}),
        &at,
    )
    .await?;
    Ok(())
}

/// Admit one bounded repair attempt; exhausted limits wait for input instead.
async fn repair(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    work: &str,
    attempt_id: &str,
    attempt: &sqlx::sqlite::SqliteRow,
    diagnostics: &Value,
    timeout_ms: u64,
) -> Result<Option<PlanningLaunch>, StoreError> {
    let binding_id: String = attempt.try_get("binding_id")?;
    let binding = planning_admission::load_binding(tx, owner, work, Some(&binding_id))
        .await?
        .ok_or(StoreError::Corrupt("work binding"))?;
    let repair = planning_admission::Repair {
        attempt_id,
        diagnostics,
    };
    match planning_admission::admit_planning_tx(tx, owner, work, &binding, Some(repair), timeout_ms)
        .await
    {
        Ok(launch) => Ok(Some(launch)),
        Err(StoreError::BudgetExceeded(code)) => {
            sqlx::query("UPDATE orchestration_works SET state='waiting_for_input',reason='budget_exhausted' WHERE owner_id=? AND work_id=?")
                .bind(owner).bind(work).execute(&mut **tx).await?;
            events::bump_work(tx, owner, work, "planning_exhausted",
                &json!({"attemptId": attempt_id, "code": code, "state": "waiting_for_input", "reason": "budget_exhausted"}),
                &stamp(now())).await?;
            Ok(None)
        }
        Err(StoreError::Conflict("connection_evidence_stale")) => {
            sqlx::query("UPDATE orchestration_works SET state='waiting_for_connection',reason='connection_evidence_stale' WHERE owner_id=? AND work_id=?")
                .bind(owner).bind(work).execute(&mut **tx).await?;
            events::bump_work(tx, owner, work, "planning_held",
                &json!({"attemptId": attempt_id, "state": "waiting_for_connection", "reason": "connection_evidence_stale"}),
                &stamp(now())).await?;
            Ok(None)
        }
        Err(error) => Err(error),
    }
}
