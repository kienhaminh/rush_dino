//! Persist process identities and sanitized results without treating receipt replay as launch authority.
use super::{
    budget_settlement, cancellation, decode, events, now, stamp, ReservationSettlement, StoreError,
    WorkStore,
};
use serde_json::{json, Value};
use sqlx::{Row, Sqlite, Transaction};
impl WorkStore {
    pub async fn record_process(
        &self,
        id: &str,
        pid: u32,
        token: &str,
        start_marker: Option<&str>,
    ) -> Result<(), StoreError> {
        let n=sqlx::query("UPDATE orchestration_invocations SET state='running',process_id=?,process_token=?,process_start_marker=? WHERE invocation_id=? AND state='launch_intent'").bind(i64::from(pid)).bind(token).bind(start_marker).bind(id).execute(&self.pool).await?.rows_affected();
        if n != 1 {
            return Err(StoreError::conflict("invocation_state_changed"));
        }
        Ok(())
    }
    pub async fn finish_invocation(
        &self,
        id: &str,
        result: &Value,
        settlement: ReservationSettlement,
        known: bool,
        no_launch: bool,
    ) -> Result<(), StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        record_result_tx(&mut tx, id, result, settlement, known, no_launch).await?;
        tx.commit().await?;
        Ok(())
    }
    pub async fn connection_evidence(
        &self,
        owner: &str,
        connection: &str,
        work: Option<&str>,
    ) -> Result<Vec<Value>, StoreError> {
        let rows=sqlx::query("SELECT invocation_id,work_id,class,task,context_fingerprint,requested_model,state,result_json,created_at,expires_at FROM orchestration_invocations WHERE owner_id=? AND connection_id=? AND class<>'planning' AND (? IS NULL OR work_id=?) ORDER BY rowid DESC LIMIT 256")
    .bind(owner).bind(connection).bind(work).bind(work).fetch_all(&self.pool).await?;
        rows.into_iter().map(|r|Ok(json!({"invocationId":r.try_get::<String,_>("invocation_id")?,"workId":r.try_get::<String,_>("work_id")?,"class":r.try_get::<String,_>("class")?,"task":r.try_get::<String,_>("task")?,"contextFingerprint":r.try_get::<String,_>("context_fingerprint")?,"requestedModel":r.try_get::<Option<String>,_>("requested_model")?,"state":r.try_get::<String,_>("state")?,"result":r.try_get::<Option<String>,_>("result_json")?.map(|s|decode::<Value>(s,"probe result")).transpose()?,"observedAt":r.try_get::<String,_>("created_at")?,"expiresAt":r.try_get::<String,_>("expires_at")?}))).collect()
    }
    pub async fn recover_probe_intents(&self) -> Result<(), StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let rows=sqlx::query("SELECT invocation_id,owner_id,work_id FROM orchestration_invocations WHERE state IN ('launch_intent','running')").fetch_all(&mut *tx).await?;
        for row in rows {
            let id: String = row.try_get("invocation_id")?;
            let owner: String = row.try_get("owner_id")?;
            let work: String = row.try_get("work_id")?;
            budget_settlement::settle_tx(
                &mut tx,
                &owner,
                &work,
                &id,
                ReservationSettlement::Unknown,
            )
            .await?;
            sqlx::query(
                "UPDATE orchestration_invocations SET state='unknown' WHERE invocation_id=?",
            )
            .bind(&id)
            .execute(&mut *tx)
            .await?;
            // A planner intent interrupted by restart is never redispatched automatically.
            sqlx::query("UPDATE orchestration_planning_attempts SET state='unknown',outcome_code='unknown_after_restart',updated_at=? WHERE attempt_id=? AND state='pending'")
                .bind(stamp(now()))
                .bind(&id)
                .execute(&mut *tx)
                .await?;
            sqlx::query("UPDATE orchestration_works SET state='unknown',reason='invocation_unresolved' WHERE owner_id=? AND work_id=?").bind(&owner).bind(&work).execute(&mut *tx).await?;
            events::bump_work(
                &mut tx,
                &owner,
                &work,
                "invocation_unknown_after_restart",
                &json!({"invocationId":id}),
                &stamp(now()),
            )
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }
}

/// Record a sanitized result and settle its reservation inside the caller's transaction.
/// Unknown effects keep their holds and mark the Work unknown.
pub(super) async fn record_result_tx(
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
    result: &Value,
    settlement: ReservationSettlement,
    known: bool,
    no_launch: bool,
) -> Result<(String, String), StoreError> {
    let row = sqlx::query(
        "SELECT owner_id,work_id,state FROM orchestration_invocations WHERE invocation_id=?",
    )
    .bind(id)
    .fetch_one(&mut **tx)
    .await?;
    let owner: String = row.try_get("owner_id")?;
    let work: String = row.try_get("work_id")?;
    if !matches!(
        row.try_get::<String, _>("state")?.as_str(),
        "running" | "launch_intent"
    ) {
        return Err(StoreError::conflict("invocation_already_finished"));
    }
    budget_settlement::settle_tx(tx, &owner, &work, id, settlement).await?;
    let state = if !known {
        "unknown"
    } else if no_launch {
        "no_launch"
    } else {
        "completed"
    };
    sqlx::query("UPDATE orchestration_invocations SET state=?,result_json=? WHERE invocation_id=?")
        .bind(state)
        .bind(result.to_string())
        .bind(id)
        .execute(&mut **tx)
        .await?;
    if !known {
        sqlx::query("UPDATE orchestration_works SET state='unknown',reason='invocation_unresolved' WHERE owner_id=? AND work_id=?").bind(&owner).bind(&work).execute(&mut **tx).await?;
    }
    events::bump_work(
        tx,
        &owner,
        &work,
        "invocation_result_recorded",
        &json!({"invocationId":id,"state":state,"result":result}),
        &stamp(now()),
    )
    .await?;
    if result["code"] == "execution_timeout" {
        cancellation::fence_expired_tx(tx, &owner, &work).await?;
    }
    cancellation::settle_fence_tx(tx, &owner, &work).await?;
    Ok((owner, work))
}
