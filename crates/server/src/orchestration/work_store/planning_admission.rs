//! One transaction reserves planning budget, writes launch intent and binds the attempt.
use super::{
    cancellation, decode, events, ledger, now, planning_input, stamp, ReservationRequest,
    StoreError, WorkStore,
};
use chrono::{DateTime, Duration, Utc};
use rushdino_common::{PilotBudget, PilotWorkspace};
use serde_json::{json, Value};
use sqlx::{Row, Sqlite, Transaction};

/// The durable binding a resume validated; dispatch never re-selects a connection.
#[derive(Clone, Debug)]
pub(in crate::orchestration) struct PlanningBinding {
    pub binding_id: String,
    pub connection_id: String,
    pub context_fingerprint: String,
    pub evidence_ids: Vec<String>,
    pub requested_model: Option<String>,
}

/// Everything the dispatcher needs to launch one committed planning intent.
#[derive(Clone, Debug)]
pub(in crate::orchestration) struct PlanningLaunch {
    pub attempt_id: String,
    pub connection_id: String,
    pub context_fingerprint: String,
    pub input: Vec<u8>,
    pub deadline: DateTime<Utc>,
    pub token_limit: u64,
}

/// Bounded repair context passed to the next attempt: prior attempt and typed codes only.
pub(super) struct Repair<'a> {
    pub attempt_id: &'a str,
    pub diagnostics: &'a Value,
}

impl WorkStore {
    /// Oldest queued Work that has no admitted revision yet, with its latest binding.
    /// A missing binding (e.g. queued before bindings existed) is returned as None so
    /// the dispatcher can hold that Work instead of stalling every later one.
    pub async fn next_planning_candidate(
        &self,
    ) -> Result<Option<(String, String, Option<PlanningBinding>)>, StoreError> {
        let row = sqlx::query(
            "SELECT w.owner_id,w.work_id FROM orchestration_works w \
             WHERE w.state='queued' AND w.revision_id IS NULL \
               AND NOT EXISTS(SELECT 1 FROM orchestration_probe_setups s WHERE s.work_id=w.work_id) \
             ORDER BY w.created_at, w.work_id LIMIT 1",
        )
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else { return Ok(None) };
        let owner: String = row.try_get("owner_id")?;
        let work: String = row.try_get("work_id")?;
        let mut conn = self.pool.acquire().await?;
        let binding = match load_binding(&mut conn, &owner, &work, None).await {
            Ok(binding) => binding,
            Err(StoreError::Corrupt(_)) => None,
            Err(error) => return Err(error),
        };
        Ok(Some((owner, work, binding)))
    }

    /// Admit the first planning attempt for a queued Work. CAS: still queued, no revision.
    pub async fn admit_planning(
        &self,
        owner: &str,
        work: &str,
        binding: &PlanningBinding,
        timeout_ms: u64,
    ) -> Result<PlanningLaunch, StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let current: Option<(String, Option<String>)> = sqlx::query_as(
            "SELECT state,revision_id FROM orchestration_works WHERE owner_id=? AND work_id=?",
        )
        .bind(owner)
        .bind(work)
        .fetch_optional(&mut *tx)
        .await?;
        if !matches!(current, Some((ref state, None)) if state == "queued") {
            return Err(StoreError::conflict("work_not_queued"));
        }
        let launch = admit_planning_tx(&mut tx, owner, work, binding, None, timeout_ms).await?;
        tx.commit().await?;
        Ok(launch)
    }

    /// Return a queued Work to a waiting state without launching (typed, evented).
    pub async fn hold_planning(
        &self,
        owner: &str,
        work: &str,
        state: &str,
        reason: &str,
    ) -> Result<(), StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let changed = sqlx::query("UPDATE orchestration_works SET state=?,reason=? WHERE owner_id=? AND work_id=? AND state='queued' AND revision_id IS NULL")
            .bind(state).bind(reason).bind(owner).bind(work).execute(&mut *tx).await?;
        if changed.rows_affected() == 1 {
            events::bump_work(
                &mut tx,
                owner,
                work,
                "planning_held",
                &json!({"state": state, "reason": reason}),
                &stamp(now()),
            )
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }
}

/// Load a specific binding, or the Work's latest one when `id` is None.
pub(super) async fn load_binding(
    conn: &mut sqlx::SqliteConnection,
    owner: &str,
    work: &str,
    id: Option<&str>,
) -> Result<Option<PlanningBinding>, StoreError> {
    let row = sqlx::query("SELECT binding_id,connection_id,context_fingerprint,evidence_ids_json,requested_model FROM orchestration_work_bindings WHERE owner_id=? AND work_id=? AND (? IS NULL OR binding_id=?) ORDER BY created_at DESC, rowid DESC LIMIT 1")
        .bind(owner).bind(work).bind(id).bind(id).fetch_optional(&mut *conn).await?;
    row.map(|r| {
        Ok(PlanningBinding {
            binding_id: r.try_get("binding_id")?,
            connection_id: r.try_get("connection_id")?,
            context_fingerprint: r.try_get("context_fingerprint")?,
            evidence_ids: decode(r.try_get("evidence_ids_json")?, "binding evidence")?,
            requested_model: r.try_get("requested_model")?,
        })
    })
    .transpose()
}

/// Reserve, write invocation intent and bind the attempt in the caller's transaction.
/// The ledger enforces planning/attempt/token/deadline limits; nothing resets them.
pub(super) async fn admit_planning_tx(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    work: &str,
    binding: &PlanningBinding,
    repair: Option<Repair<'_>>,
    timeout_ms: u64,
) -> Result<PlanningLaunch, StoreError> {
    // The durable cancel fence closes every new launch intent for the Work.
    if cancellation::fenced_tx(tx, owner, work).await? {
        return Err(StoreError::conflict("work_cancelled"));
    }
    let unresolved: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM orchestration_invocations WHERE state IN ('launch_intent','running','unknown'))").fetch_one(&mut **tx).await?;
    if unresolved {
        return Err(StoreError::conflict("invocation_unresolved"));
    }
    // Freshness is checked before reservation so stale evidence never consumes an attempt.
    if !evidence_fresh_tx(tx, owner, work, binding).await? {
        return Err(StoreError::conflict("connection_evidence_stale"));
    }
    let row = sqlx::query("SELECT request,objective,criteria_json,policy_snapshot_json,budget_limits_json,deadline_at,revision_id FROM orchestration_works WHERE owner_id=? AND work_id=?")
        .bind(owner).bind(work).fetch_optional(&mut **tx).await?.ok_or(StoreError::NotFound)?;
    let budget: PilotBudget = decode(row.try_get("budget_limits_json")?, "budget snapshot")?;
    let policy: Value = decode(row.try_get("policy_snapshot_json")?, "policy snapshot")?;
    let workspace: PilotWorkspace = serde_json::from_value(policy["workspace"].clone())
        .map_err(|_| StoreError::Corrupt("policy snapshot"))?;
    let criteria: Vec<String> = decode(row.try_get("criteria_json")?, "criteria")?;
    let base_revision: Option<String> = row.try_get("revision_id")?;
    let ordinal: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM orchestration_planning_attempts WHERE owner_id=? AND work_id=?",
    )
    .bind(owner)
    .bind(work)
    .fetch_one(&mut **tx)
    .await?;
    let ordinal = u32::try_from(ordinal + 1).map_err(|_| StoreError::Corrupt("attempt ordinal"))?;
    let token_limit = (budget.max_tokens / u64::from(budget.max_planning_attempts.max(1))).max(1);
    let attempt_id = uuid::Uuid::new_v4().to_string();
    let reservation = ledger::reserve_tx(
        tx,
        owner,
        work,
        &ReservationRequest {
            reservation_id: attempt_id.clone(),
            kind: "planning".into(),
            tokens: token_limit,
            estimated_cost_usd: Some(0.0),
            process_slots: 1,
            planning: true,
            deadline: Utc::now() + Duration::milliseconds(timeout_ms as i64),
        },
    )
    .await?;
    let deadline_text = stamp(reservation.deadline);
    let repair_value = repair
        .as_ref()
        .map(|r| json!({"attemptId": r.attempt_id, "diagnostics": r.diagnostics}));
    let (input_json, input_digest) = planning_input::render(&planning_input::PlannerInput {
        work_id: work,
        ordinal,
        base_revision_id: base_revision.as_deref(),
        request: &row.try_get::<String, _>("request")?,
        objective: row.try_get::<Option<String>, _>("objective")?.as_deref(),
        criteria: &criteria,
        workspace: &workspace,
        budget: &budget,
        deadline: &deadline_text,
        token_limit,
        requested_model: binding.requested_model.as_deref(),
        repair: repair_value.as_ref(),
    })?;
    let at = stamp(now());
    sqlx::query("INSERT INTO orchestration_invocations(invocation_id,owner_id,work_id,command_id,connection_id,class,task,context_fingerprint,requested_model,state,created_at,expires_at) VALUES(?,?,?,?,?,'planning','planner',?,?,'launch_intent',?,?)")
        .bind(&attempt_id).bind(owner).bind(work).bind(format!("planning:{attempt_id}")).bind(&binding.connection_id)
        .bind(&binding.context_fingerprint).bind(&binding.requested_model).bind(&at).bind(&deadline_text)
        .execute(&mut **tx).await?;
    sqlx::query("INSERT INTO orchestration_planning_attempts(attempt_id,owner_id,work_id,ordinal,repair_of,binding_id,base_revision_id,connection_id,context_fingerprint,requested_model,synthetic,token_limit,input_json,input_digest,state,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?,?,1,?,?,?,'pending',?,?)")
        .bind(&attempt_id).bind(owner).bind(work).bind(i64::from(ordinal)).bind(repair.as_ref().map(|r| r.attempt_id))
        .bind(&binding.binding_id).bind(&base_revision).bind(&binding.connection_id).bind(&binding.context_fingerprint)
        .bind(&binding.requested_model).bind(i64::try_from(token_limit).unwrap_or(i64::MAX)).bind(&input_json).bind(&input_digest)
        .bind(&at).bind(&at).execute(&mut **tx).await?;
    sqlx::query(
        "UPDATE orchestration_works SET state='planning',reason=? WHERE owner_id=? AND work_id=?",
    )
    .bind(if repair.is_some() {
        "plan_repair"
    } else {
        "planning"
    })
    .bind(owner)
    .bind(work)
    .execute(&mut **tx)
    .await?;
    events::bump_work(
        tx,
        owner,
        work,
        "planning_attempt_intent",
        &json!({"attemptId": attempt_id, "ordinal": ordinal, "repairOf": repair.as_ref().map(|r| r.attempt_id),
            "connectionId": binding.connection_id, "inputDigest": input_digest, "deadline": deadline_text,
            "synthetic": true}),
        &at,
    )
    .await?;
    Ok(PlanningLaunch {
        attempt_id,
        connection_id: binding.connection_id.clone(),
        context_fingerprint: binding.context_fingerprint.clone(),
        input: input_json.into_bytes(),
        deadline: reservation.deadline,
        token_limit,
    })
}

/// Every evidence receipt behind the binding must still be completed, unexpired
/// and bound to the same owner, Work, connection and context.
async fn evidence_fresh_tx(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    work: &str,
    binding: &PlanningBinding,
) -> Result<bool, StoreError> {
    let at = stamp(now());
    for id in &binding.evidence_ids {
        let fresh: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM orchestration_invocations WHERE invocation_id=? AND owner_id=? AND work_id=? AND connection_id=? AND context_fingerprint=? AND state='completed' AND class<>'planning' AND expires_at>?)")
            .bind(id).bind(owner).bind(work).bind(&binding.connection_id)
            .bind(&binding.context_fingerprint).bind(&at).fetch_one(&mut **tx).await?;
        if !fresh {
            return Ok(false);
        }
    }
    Ok(!binding.evidence_ids.is_empty())
}
