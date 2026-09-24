//! One transaction admits the command, charges its shared budget and records intent.
use super::{command, events, ledger, now, stamp, ReservationRequest, StoreError, WorkStore};
use chrono::{Duration, Utc};
use rushdino_common::orchestration::ProbeCommand;
use serde_json::{json, Value};
pub(in crate::orchestration) struct ProbeAdmission<'a> {
    pub owner: &'a str,
    pub work_id: &'a str,
    pub connection_id: &'a str,
    pub command: &'a ProbeCommand,
    pub digest: &'a str,
    pub expected_version: u64,
    pub timeout_ms: u64,
    pub freshness_seconds: u64,
    pub tokens: u64,
}
impl WorkStore {
    pub async fn admit_probe(&self, a: ProbeAdmission<'_>) -> Result<Value, StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if let Some(v) =
            command::replay(&mut tx, a.owner, a.work_id, &a.command.command_id, a.digest).await?
        {
            tx.commit().await?;
            return Ok(v);
        }
        command::check_work(
            &mut tx,
            a.owner,
            a.work_id,
            a.expected_version,
            &a.command.expected_revision_id,
        )
        .await?;
        let unresolved:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM orchestration_invocations WHERE state IN ('launch_intent','running','unknown'))").fetch_one(&mut *tx).await?;
        if unresolved {
            return Err(StoreError::conflict("invocation_unresolved"));
        }
        let invocation_id = uuid::Uuid::new_v4().to_string();
        let reservation = ledger::reserve_tx(
            &mut tx,
            a.owner,
            a.work_id,
            &ReservationRequest {
                reservation_id: invocation_id.clone(),
                kind: format!("probe_{}", a.command.class.as_str()),
                tokens: a.tokens,
                estimated_cost_usd: Some(0.0),
                process_slots: 1,
                planning: false,
                deadline: Utc::now() + Duration::milliseconds(a.timeout_ms as i64),
            },
        )
        .await?;
        let at = stamp(now());
        let expires = stamp(now() + Duration::seconds(a.freshness_seconds as i64));
        sqlx::query("INSERT INTO orchestration_invocations(invocation_id,owner_id,work_id,command_id,connection_id,class,task,context_fingerprint,requested_model,state,created_at,expires_at) VALUES(?,?,?,?,?,?,?,?,?,'launch_intent',?,?)")
   .bind(&invocation_id).bind(a.owner).bind(a.work_id).bind(&a.command.command_id).bind(a.connection_id).bind(a.command.class.as_str()).bind(a.command.task.as_str()).bind(&a.command.context_fingerprint).bind(&a.command.requested_model).bind(&at).bind(expires).execute(&mut *tx).await?;
        events::bump_work(&mut tx,a.owner,a.work_id,"invocation_launch_intent",&json!({"invocationId":invocation_id,"connectionId":a.connection_id,"class":a.command.class,"task":a.command.task,"deadline":reservation.deadline}),&at).await?;
        let v = command::receipt(
            &mut tx,
            a.owner,
            a.work_id,
            &a.command.command_id,
            a.digest,
            "probe",
            json!({"invocationId":invocation_id,"deadline":reservation.deadline}),
        )
        .await?;
        tx.commit().await?;
        Ok(v)
    }
    pub async fn unresolved_invocations(&self) -> Result<bool, StoreError> {
        Ok(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM orchestration_invocations WHERE state IN ('launch_intent','running','unknown'))").fetch_one(&self.pool).await?)
    }
}
