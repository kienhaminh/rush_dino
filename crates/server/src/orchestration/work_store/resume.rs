//! Resume queues only an eligible waiting Work and preserves its admission snapshot.
//! The validated connection binding is durable so dispatch launches exactly it.
use super::{budget_accounting, command, decode, events, now, stamp, StoreError, WorkStore};
use rushdino_common::orchestration::ResumeCommand;
use rushdino_common::PilotBudget;
use serde_json::{json, Value};
pub(in crate::orchestration) struct ResumeBinding<'a> {
    pub connection: &'a str,
    pub fingerprint: &'a str,
    pub evidence_ids: &'a [String],
    pub requested_model: Option<&'a str>,
}
impl WorkStore {
    pub async fn resume_work(
        &self,
        owner: &str,
        work: &str,
        c: &ResumeCommand,
        digest: &str,
        binding: ResumeBinding<'_>,
    ) -> Result<Value, StoreError> {
        let ResumeBinding {
            connection,
            fingerprint,
            evidence_ids,
            requested_model,
        } = binding;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if let Some(v) = command::replay(&mut tx, owner, work, &c.command_id, digest).await? {
            tx.commit().await?;
            return Ok(v);
        }
        command::check_work(
            &mut tx,
            owner,
            work,
            c.expected_work_version,
            &c.expected_revision_id,
        )
        .await?;
        let pending:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM orchestration_invocations WHERE state IN ('launch_intent','running','unknown'))").fetch_one(&mut *tx).await?;
        if pending {
            return Err(StoreError::conflict("invocation_unresolved"));
        }
        let (request, budget): (String, String) = sqlx::query_as(
            "SELECT request,budget_limits_json FROM orchestration_works WHERE owner_id=? AND work_id=?",
        )
        .bind(owner)
        .bind(work)
        .fetch_one(&mut *tx)
        .await?;
        if request.trim().is_empty() {
            return Err(StoreError::conflict("requirement_missing"));
        }
        // Resume never grants new planning attempts; exhausted limits stay exhausted.
        let budget: PilotBudget = decode(budget, "budget snapshot")?;
        let rows = sqlx::query(budget_accounting::RESERVATIONS)
            .bind(owner)
            .bind(work)
            .fetch_all(&mut *tx)
            .await?;
        let accounted = budget_accounting::account(&rows)?;
        if accounted.planning_attempts >= u64::from(budget.max_planning_attempts) {
            return Err(StoreError::budget("planning_attempt_limit_reached"));
        }
        for id in evidence_ids {
            let fresh:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM orchestration_invocations WHERE invocation_id=? AND owner_id=? AND work_id=? AND connection_id=? AND context_fingerprint=? AND state='completed' AND expires_at>?)").bind(id).bind(owner).bind(work).bind(connection).bind(fingerprint).bind(stamp(now())).fetch_one(&mut *tx).await?;
            if !fresh {
                return Err(StoreError::conflict("connection_evidence_stale"));
            }
        }
        let binding_id = format!("bind_{}", uuid::Uuid::new_v4());
        let at = stamp(now());
        sqlx::query("INSERT INTO orchestration_work_bindings(binding_id,owner_id,work_id,command_id,task,connection_id,context_fingerprint,evidence_ids_json,requested_model,created_at) VALUES(?,?,?,?,'planner',?,?,?,?,?)")
            .bind(&binding_id).bind(owner).bind(work).bind(&c.command_id).bind(connection).bind(fingerprint)
            .bind(json!(evidence_ids).to_string()).bind(requested_model).bind(&at)
            .execute(&mut *tx).await?;
        sqlx::query("UPDATE orchestration_works SET state='queued',reason='connection_ready' WHERE owner_id=? AND work_id=?").bind(owner).bind(work).execute(&mut *tx).await?;
        events::bump_work(&mut tx,owner,work,"work_resumed",&json!({"connectionId":connection,"contextFingerprint":fingerprint,"bindingId":binding_id,"task":c.payload.task,"state":"queued"}),&at).await?;
        let v = command::receipt(
            &mut tx,
            owner,
            work,
            &c.command_id,
            digest,
            "resume",
            json!({"connectionId":connection,"bindingId":binding_id,"state":"queued"}),
        )
        .await?;
        tx.commit().await?;
        Ok(v)
    }
}
