//! Durable Work-wide cancel fence. The fence and its receipt commit before any signal;
//! the Work becomes cancelled only once no launch of it remains unresolved.
use super::{
    budget_settlement, command, events, now, stamp, ReservationSettlement, StoreError, WorkStore,
};
use serde_json::{json, Value};
use sqlx::{Row, Sqlite, Transaction};

/// An unresolved launch of this Work that no live owner will report on.
pub(in crate::orchestration) struct CleanupTarget {
    pub invocation_id: String,
    pub pid: Option<u32>,
    pub start_marker: Option<String>,
}

const UNRESOLVED: &str = "state IN ('launch_intent','running','unknown')";

impl WorkStore {
    /// Restart cannot grant an interrupted process extra time beyond the Work deadline.
    pub async fn fence_expired(&self, owner: &str, work: &str) -> Result<(), StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        fence_expired_tx(&mut tx, owner, work).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Commit the receipt plus fence atomically. A failed transaction leaves neither.
    pub async fn cancel_work(
        &self,
        owner: &str,
        work: &str,
        command_id: &str,
        digest: &str,
    ) -> Result<Value, StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if let Some(v) = command::replay(&mut tx, owner, work, command_id, digest).await? {
            tx.commit().await?;
            return Ok(v);
        }
        let state: String = sqlx::query_scalar(
            "SELECT state FROM orchestration_works WHERE owner_id=? AND work_id=?",
        )
        .bind(owner)
        .bind(work)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(StoreError::NotFound)?;
        let setup: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM orchestration_probe_setups WHERE owner_id=? AND work_id=?)",
        )
        .bind(owner)
        .bind(work)
        .fetch_one(&mut *tx)
        .await?;
        if setup {
            return Err(StoreError::conflict("setup_work_not_cancellable"));
        }
        // History is never rewritten: whichever of cancel and completion commits first wins.
        match state.as_str() {
            "completed" => return Err(StoreError::conflict("work_already_completed")),
            "failed" => return Err(StoreError::conflict("work_already_failed")),
            _ => {}
        }
        let at = stamp(now());
        if !fenced_tx(&mut tx, owner, work).await? {
            sqlx::query("INSERT INTO orchestration_cancellations(owner_id,work_id,command_id,kind,reason,cleanup_state,created_at,updated_at) VALUES(?,?,?,'user','user_cancelled','pending',?,?)")
                .bind(owner).bind(work).bind(command_id).bind(&at).bind(&at)
                .execute(&mut *tx).await?;
            fence_work_tx(&mut tx, owner, work, &state, "cancel_requested", &at).await?;
        }
        let extra = json!({"state": current_state(&mut tx, owner, work).await?,
            "cancellation": cancellation_tx(&mut tx, owner, work).await?});
        let v = command::receipt(&mut tx, owner, work, command_id, digest, "cancel", extra).await?;
        tx.commit().await?;
        Ok(v)
    }

    /// Fence a Work whose running launch lost its policy grant. Same cleanup as cancel.
    pub async fn fence_revoked(&self, owner: &str, work: &str) -> Result<(), StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let state: Option<String> = sqlx::query_scalar(
            "SELECT state FROM orchestration_works WHERE owner_id=? AND work_id=?",
        )
        .bind(owner)
        .bind(work)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(state) = state else {
            return Err(StoreError::NotFound);
        };
        if !fenced_tx(&mut tx, owner, work).await?
            && !matches!(state.as_str(), "completed" | "failed" | "cancelled")
        {
            let at = stamp(now());
            sqlx::query("INSERT INTO orchestration_cancellations(owner_id,work_id,command_id,kind,reason,cleanup_state,created_at,updated_at) VALUES(?,?,NULL,'policy_revoked','connection_policy_revoked','pending',?,?)")
                .bind(owner).bind(work).bind(&at).bind(&at)
                .execute(&mut *tx).await?;
            fence_work_tx(&mut tx, owner, work, &state, "revocation_fenced", &at).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Whether the Work owning this invocation is fenced. Read under the launch window.
    pub async fn invocation_fenced(&self, invocation: &str) -> Result<bool, StoreError> {
        Ok(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM orchestration_invocations i JOIN orchestration_cancellations c ON c.owner_id=i.owner_id AND c.work_id=i.work_id WHERE i.invocation_id=?)")
            .bind(invocation).fetch_one(&self.pool).await?)
    }

    /// Unfenced Works with a launch interrupted by restart, for startup revocation checks.
    pub async fn interrupted_launches(
        &self,
    ) -> Result<Vec<(String, String, String, String)>, StoreError> {
        Ok(sqlx::query_as("SELECT DISTINCT i.owner_id,i.work_id,i.connection_id,i.context_fingerprint FROM orchestration_invocations i WHERE i.state IN ('launch_intent','running','unknown') AND i.result_json IS NULL AND NOT EXISTS(SELECT 1 FROM orchestration_probe_setups s WHERE s.work_id=i.work_id) AND NOT EXISTS(SELECT 1 FROM orchestration_cancellations c WHERE c.work_id=i.work_id)")
            .fetch_all(&self.pool).await?)
    }

    /// Fenced Works whose cleanup has not completed, oldest first.
    pub async fn pending_cancellations(&self) -> Result<Vec<(String, String)>, StoreError> {
        Ok(sqlx::query_as("SELECT owner_id,work_id FROM orchestration_cancellations WHERE cleanup_state<>'completed' ORDER BY created_at")
            .fetch_all(&self.pool).await?)
    }

    /// Unresolved launches of a Work with no recorded owner verdict (interrupted by restart).
    pub async fn cleanup_targets(
        &self,
        owner: &str,
        work: &str,
    ) -> Result<Vec<CleanupTarget>, StoreError> {
        let rows = sqlx::query(&format!("SELECT invocation_id,process_id,process_start_marker FROM orchestration_invocations WHERE owner_id=? AND work_id=? AND {UNRESOLVED} AND result_json IS NULL"))
            .bind(owner).bind(work).fetch_all(&self.pool).await?;
        rows.into_iter()
            .map(|r| {
                Ok(CleanupTarget {
                    invocation_id: r.try_get("invocation_id")?,
                    pid: r
                        .try_get::<Option<i64>, _>("process_id")?
                        .and_then(|pid| u32::try_from(pid).ok()),
                    start_marker: r.try_get("process_start_marker")?,
                })
            })
            .collect()
    }

    /// Record that a verified, unowned process tree is gone. Usage stays unknown and held.
    pub async fn record_external_stop(&self, invocation: &str) -> Result<(), StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query(&format!("SELECT owner_id,work_id FROM orchestration_invocations WHERE invocation_id=? AND {UNRESOLVED} AND result_json IS NULL"))
            .bind(invocation).fetch_optional(&mut *tx).await?;
        let Some(row) = row else {
            return Err(StoreError::conflict("invocation_already_finished"));
        };
        let owner: String = row.try_get("owner_id")?;
        let work: String = row.try_get("work_id")?;
        let result =
            json!({"code": "stopped_after_restart", "processStopped": true, "effectsKnown": false});
        resolve_stopped_tx(&mut tx, &owner, &work, invocation, Some(&result)).await?;
        settle_fence_tx(&mut tx, &owner, &work).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Ownership or liveness could not be established; report, never guess.
    pub async fn record_cleanup_unknown(
        &self,
        owner: &str,
        work: &str,
        invocation: &str,
        code: &str,
    ) -> Result<(), StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let at = stamp(now());
        let changed = sqlx::query("UPDATE orchestration_cancellations SET cleanup_state='unknown',outcome_code=?,updated_at=? WHERE owner_id=? AND work_id=? AND (cleanup_state<>'unknown' OR outcome_code IS NOT ?)")
            .bind(code).bind(&at).bind(owner).bind(work).bind(code).execute(&mut *tx).await?;
        if changed.rows_affected() == 1 {
            sqlx::query("UPDATE orchestration_works SET state='unknown',reason=? WHERE owner_id=? AND work_id=? AND state NOT IN ('completed','failed','cancelled')")
                .bind(code).bind(owner).bind(work).execute(&mut *tx).await?;
            events::bump_work(
                &mut tx,
                owner,
                work,
                "cancel_cleanup_unknown",
                &json!({"invocationId": invocation, "code": code}),
                &at,
            )
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }
}

pub(super) async fn fenced_tx(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    work: &str,
) -> Result<bool, StoreError> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM orchestration_cancellations WHERE owner_id=? AND work_id=?)",
    )
    .bind(owner)
    .bind(work)
    .fetch_one(&mut **tx)
    .await?)
}

/// Move a freshly fenced Work toward cancellation; unknown stays unknown until resolved.
async fn fence_work_tx(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    work: &str,
    state: &str,
    event: &str,
    at: &str,
) -> Result<(), StoreError> {
    if !matches!(state, "unknown" | "cancelled") {
        sqlx::query("UPDATE orchestration_works SET state='cancelling',reason='cancel_cleanup_pending' WHERE owner_id=? AND work_id=?")
            .bind(owner).bind(work).execute(&mut **tx).await?;
    }
    let payload = json!({"priorState": state, "state": current_state(tx, owner, work).await?});
    events::bump_work(tx, owner, work, event, &payload, at).await?;
    settle_fence_tx(tx, owner, work).await
}

/// Record a system fence when a launch was stopped by the Work's own deadline, so the
/// expiry takes the same cleanup path as cancel and ends as a budget-exhausted failure.
pub(super) async fn fence_expired_tx(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    work: &str,
) -> Result<(), StoreError> {
    let at = stamp(now());
    let expired: bool = sqlx::query_scalar(
        "SELECT deadline_at<=? FROM orchestration_works WHERE owner_id=? AND work_id=?",
    )
    .bind(&at)
    .bind(owner)
    .bind(work)
    .fetch_one(&mut **tx)
    .await?;
    if !expired || fenced_tx(tx, owner, work).await? {
        return Ok(());
    }
    sqlx::query("INSERT INTO orchestration_cancellations(owner_id,work_id,command_id,kind,reason,cleanup_state,created_at,updated_at) VALUES(?,?,NULL,'deadline_expired','budget_exhausted','pending',?,?)")
        .bind(owner).bind(work).bind(&at).bind(&at)
        .execute(&mut **tx).await?;
    events::bump_work(
        tx,
        owner,
        work,
        "deadline_fenced",
        &json!({"reason": "budget_exhausted"}),
        &at,
    )
    .await?;
    Ok(())
}

/// A launch whose process tree is proven gone no longer blocks the fence. Its usage
/// is settled as finished-but-unknown, so the full reservation stays held.
async fn resolve_stopped_tx(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    work: &str,
    invocation: &str,
    result: Option<&Value>,
) -> Result<(), StoreError> {
    budget_settlement::settle_tx(
        tx,
        owner,
        work,
        invocation,
        ReservationSettlement::Finished {
            actual_tokens: None,
            actual_cost_usd: None,
        },
    )
    .await?;
    // Touching result_json at all would trip its write-once trigger; set it only when absent.
    match result {
        Some(result) => sqlx::query("UPDATE orchestration_invocations SET state='completed',result_json=? WHERE invocation_id=? AND result_json IS NULL")
            .bind(result.to_string()).bind(invocation).execute(&mut **tx).await?,
        None => sqlx::query("UPDATE orchestration_invocations SET state='completed' WHERE invocation_id=?")
            .bind(invocation).execute(&mut **tx).await?,
    };
    let code: String = sqlx::query_scalar("SELECT COALESCE(json_extract(result_json,'$.code'),'stopped') FROM orchestration_invocations WHERE invocation_id=?")
        .bind(invocation).fetch_one(&mut **tx).await?;
    let at = stamp(now());
    sqlx::query("UPDATE orchestration_planning_attempts SET state='failed',outcome_code=COALESCE(outcome_code,?),updated_at=? WHERE attempt_id=? AND state IN ('pending','unknown')")
        .bind(&code).bind(&at).bind(invocation).execute(&mut **tx).await?;
    sqlx::query("UPDATE orchestration_coding_attempts SET state='failed',outcome_code=?,updated_at=? WHERE attempt_id=? AND state IN ('pending','unknown')").bind(&code).bind(&at).bind(invocation).execute(&mut **tx).await?;
    events::bump_work(
        tx,
        owner,
        work,
        "invocation_stopped",
        &json!({"invocationId": invocation, "code": code}),
        &at,
    )
    .await?;
    Ok(())
}

/// Conclude a fence once no launch of the Work remains unresolved. A launch whose owner
/// reported an unresolved tree keeps the fence unknown instead of claiming it stopped.
pub(super) async fn settle_fence_tx(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    work: &str,
) -> Result<(), StoreError> {
    let fence = sqlx::query(
        "SELECT kind,reason,cleanup_state FROM orchestration_cancellations WHERE owner_id=? AND work_id=?",
    )
    .bind(owner)
    .bind(work)
    .fetch_optional(&mut **tx)
    .await?;
    let Some(fence) = fence else { return Ok(()) };
    if fence.try_get::<String, _>("cleanup_state")? == "completed" {
        return Ok(());
    }
    let stopped: Vec<String> = sqlx::query_scalar("SELECT invocation_id FROM orchestration_invocations WHERE owner_id=? AND work_id=? AND state='unknown' AND result_json IS NOT NULL AND json_extract(result_json,'$.processStopped')=1")
        .bind(owner).bind(work).fetch_all(&mut **tx).await?;
    for invocation in &stopped {
        resolve_stopped_tx(tx, owner, work, invocation, None).await?;
    }
    let (live, unknown): (bool, bool) = sqlx::query_as("SELECT EXISTS(SELECT 1 FROM orchestration_invocations WHERE owner_id=?1 AND work_id=?2 AND (state IN ('launch_intent','running') OR (state='unknown' AND result_json IS NULL))), EXISTS(SELECT 1 FROM orchestration_invocations WHERE owner_id=?1 AND work_id=?2 AND state='unknown' AND result_json IS NOT NULL)")
        .bind(owner).bind(work).fetch_one(&mut **tx).await?;
    let at = stamp(now());
    if live {
        return Ok(());
    }
    if unknown {
        let changed = sqlx::query("UPDATE orchestration_cancellations SET cleanup_state='unknown',outcome_code='process_tree_unknown',updated_at=? WHERE owner_id=? AND work_id=? AND cleanup_state='pending'")
            .bind(&at).bind(owner).bind(work).execute(&mut **tx).await?;
        if changed.rows_affected() == 1 {
            events::bump_work(
                tx,
                owner,
                work,
                "cancel_cleanup_unknown",
                &json!({"code": "process_tree_unknown"}),
                &at,
            )
            .await?;
        }
        return Ok(());
    }
    let reason: String = fence.try_get("reason")?;
    let (state, event) = if fence.try_get::<String, _>("kind")? == "deadline_expired" {
        ("failed", "work_expired")
    } else {
        ("cancelled", "work_cancelled")
    };
    sqlx::query("UPDATE orchestration_cancellations SET cleanup_state='completed',outcome_code='stopped',updated_at=? WHERE owner_id=? AND work_id=?")
        .bind(&at).bind(owner).bind(work).execute(&mut **tx).await?;
    sqlx::query("UPDATE orchestration_runs SET state=?,updated_at=? WHERE owner_id=? AND work_id=? AND state NOT IN ('completed','failed','cancelled')")
        .bind(state).bind(&at).bind(owner).bind(work).execute(&mut **tx).await?;
    sqlx::query("UPDATE orchestration_works SET state=?,reason=? WHERE owner_id=? AND work_id=? AND state NOT IN ('completed','failed','cancelled')")
        .bind(state).bind(&reason).bind(owner).bind(work).execute(&mut **tx).await?;
    events::bump_work(
        tx,
        owner,
        work,
        event,
        &json!({"reason": reason, "state": state}),
        &at,
    )
    .await?;
    Ok(())
}

async fn current_state(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    work: &str,
) -> Result<String, StoreError> {
    Ok(
        sqlx::query_scalar("SELECT state FROM orchestration_works WHERE owner_id=? AND work_id=?")
            .bind(owner)
            .bind(work)
            .fetch_one(&mut **tx)
            .await?,
    )
}

/// Public fence summary for snapshots and receipts; None when the Work is not fenced.
pub(super) async fn cancellation_tx(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    work: &str,
) -> Result<Value, StoreError> {
    let row = sqlx::query("SELECT command_id,kind,reason,cleanup_state,outcome_code,created_at,updated_at FROM orchestration_cancellations WHERE owner_id=? AND work_id=?")
        .bind(owner).bind(work).fetch_optional(&mut **tx).await?;
    row.map(|r| {
        Ok(json!({
            "commandId": r.try_get::<Option<String>, _>("command_id")?,
            "kind": r.try_get::<String, _>("kind")?,
            "reason": r.try_get::<String, _>("reason")?,
            "cleanupState": r.try_get::<String, _>("cleanup_state")?,
            "outcomeCode": r.try_get::<Option<String>, _>("outcome_code")?,
            "fencedAt": r.try_get::<String, _>("created_at")?,
            "updatedAt": r.try_get::<String, _>("updated_at")?,
        }))
    })
    .transpose()
    .map(|v| v.unwrap_or(Value::Null))
}
