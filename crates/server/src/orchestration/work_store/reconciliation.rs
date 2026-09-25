//! A durable inspection request cannot clear an unresolved execution or a cancel fence.
use super::{command, events, now, stamp, StoreError, WorkStore};
use rushdino_common::orchestration::ReconcileCommand;
use serde_json::{json, Value};
use sqlx::Row;

impl WorkStore {
    pub async fn unfinished_intents(&self) -> Result<Vec<String>, StoreError> {
        Ok(sqlx::query_scalar("SELECT invocation_id FROM orchestration_invocations WHERE state IN ('launch_intent','running') LIMIT 64")
            .fetch_all(&self.pool).await?)
    }

    /// Called under the launch gate only after the service proves there is no live owner.
    pub async fn mark_unowned_intent(&self, id: &str) -> Result<(), StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query("SELECT owner_id,work_id FROM orchestration_invocations WHERE invocation_id=? AND state IN ('launch_intent','running')")
            .bind(id).fetch_optional(&mut *tx).await?;
        let Some(row) = row else {
            return Ok(());
        };
        let owner: String = row.try_get("owner_id")?;
        let work: String = row.try_get("work_id")?;
        super::budget_settlement::settle_tx(
            &mut tx,
            &owner,
            &work,
            id,
            super::ReservationSettlement::Unknown,
        )
        .await?;
        let at = stamp(now());
        sqlx::query("UPDATE orchestration_invocations SET state='unknown' WHERE invocation_id=?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE orchestration_planning_attempts SET state='unknown',outcome_code='result_unresolved',updated_at=? WHERE attempt_id=? AND state='pending'")
            .bind(&at).bind(id).execute(&mut *tx).await?;
        sqlx::query("UPDATE orchestration_coding_attempts SET state='unknown',outcome_code='result_unresolved',updated_at=? WHERE attempt_id=? AND state='pending'").bind(stamp(now())).bind(id).execute(&mut *tx).await?;
        sqlx::query("UPDATE orchestration_runs SET state='unknown',updated_at=? WHERE run_id IN (SELECT run_id FROM orchestration_coding_attempts WHERE attempt_id=?)").bind(stamp(now())).bind(id).execute(&mut *tx).await?;
        sqlx::query("UPDATE orchestration_works SET state='unknown',reason='invocation_unresolved' WHERE owner_id=? AND work_id=?")
            .bind(&owner).bind(&work).execute(&mut *tx).await?;
        events::bump_work(
            &mut tx,
            &owner,
            &work,
            "invocation_result_unresolved",
            &json!({"invocationId": id}),
            &at,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn expire_waiting_batch(&self) -> Result<(), StoreError> {
        let rows: Vec<(String, String)> = sqlx::query_as("SELECT owner_id,work_id FROM orchestration_works w WHERE NOT EXISTS(SELECT 1 FROM orchestration_graph_revisions g WHERE g.work_id=w.work_id) AND state IN ('waiting_for_connection','waiting_for_input','verifying') AND deadline_at<=? AND NOT EXISTS(SELECT 1 FROM orchestration_budget_ledger b WHERE b.work_id=w.work_id AND b.status IN ('reserved','unknown')) ORDER BY deadline_at LIMIT 64")
            .bind(stamp(now())).fetch_all(&self.pool).await?;
        for (owner, work) in rows {
            self.expire_waiting_work(&owner, &work).await?;
        }
        Ok(())
    }

    pub async fn observe_interrupted_processes(&self) -> Result<(), StoreError> {
        let rows = sqlx::query("SELECT invocation_id,owner_id,work_id,process_id,process_start_marker FROM orchestration_invocations WHERE state='unknown' AND result_json IS NULL ORDER BY created_at LIMIT 64")
            .fetch_all(&self.pool).await?;
        for row in rows {
            let id: String = row.try_get("invocation_id")?;
            let owner: String = row.try_get("owner_id")?;
            let work: String = row.try_get("work_id")?;
            let pid = row
                .try_get::<Option<i64>, _>("process_id")?
                .and_then(|pid| u32::try_from(pid).ok());
            let marker: Option<String> = row.try_get("process_start_marker")?;
            let code = super::super::invocation::inspect_recorded_group(pid, marker.as_deref());
            let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
            let previous: Option<String> = sqlx::query_scalar("SELECT json_extract(payload_json,'$.code') FROM orchestration_events WHERE work_id=? AND event_type='interrupted_process_observed' AND json_extract(payload_json,'$.invocationId')=? ORDER BY cursor DESC LIMIT 1")
                .bind(&work).bind(&id).fetch_optional(&mut *tx).await?;
            if previous.as_deref() != Some(code) {
                events::bump_work(
                    &mut tx,
                    &owner,
                    &work,
                    "interrupted_process_observed",
                    &json!({"invocationId": id, "code": code, "effectsKnown": false}),
                    &stamp(now()),
                )
                .await?;
            }
            tx.commit().await?;
        }
        Ok(())
    }

    pub async fn request_reconciliation(
        &self,
        owner: &str,
        work: &str,
        request: &ReconcileCommand,
        digest: &str,
    ) -> Result<Value, StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if let Some(receipt) =
            command::replay(&mut tx, owner, work, &request.command_id, digest).await?
        {
            tx.commit().await?;
            return Ok(receipt);
        }
        let row = sqlx::query("SELECT work_version,revision_id FROM orchestration_works WHERE owner_id=? AND work_id=?")
            .bind(owner).bind(work).fetch_optional(&mut *tx).await?.ok_or(StoreError::NotFound)?;
        if row.try_get::<i64, _>("work_version")? as u64 != request.expected_work_version
            || row.try_get::<Option<String>, _>("revision_id")? != request.expected_revision_id
        {
            return Err(StoreError::conflict("stale_work_version"));
        }
        events::bump_work(
            &mut tx,
            owner,
            work,
            "reconciliation_requested",
            &json!({"commandId": request.command_id}),
            &stamp(now()),
        )
        .await?;
        let receipt = command::receipt(
            &mut tx,
            owner,
            work,
            &request.command_id,
            digest,
            "reconcile",
            json!({"reconciliation": "scheduled"}),
        )
        .await?;
        tx.commit().await?;
        Ok(receipt)
    }
}
