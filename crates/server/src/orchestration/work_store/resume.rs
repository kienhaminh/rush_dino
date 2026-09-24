//! Resume queues only an eligible waiting Work and preserves its admission snapshot.
use super::{command, events, now, stamp, StoreError, WorkStore};
use rushdino_common::orchestration::ResumeCommand;
use serde_json::{json, Value};
pub(in crate::orchestration) struct ResumeBinding<'a> {
    pub connection: &'a str,
    pub fingerprint: &'a str,
    pub evidence_ids: &'a [String],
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
        let request: String = sqlx::query_scalar(
            "SELECT request FROM orchestration_works WHERE owner_id=? AND work_id=?",
        )
        .bind(owner)
        .bind(work)
        .fetch_one(&mut *tx)
        .await?;
        if request.trim().is_empty() {
            return Err(StoreError::conflict("requirement_missing"));
        }
        for id in evidence_ids {
            let fresh:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM orchestration_invocations WHERE invocation_id=? AND owner_id=? AND work_id=? AND connection_id=? AND context_fingerprint=? AND state='completed' AND expires_at>?)").bind(id).bind(owner).bind(work).bind(connection).bind(fingerprint).bind(stamp(now())).fetch_one(&mut *tx).await?;
            if !fresh {
                return Err(StoreError::conflict("connection_evidence_stale"));
            }
        }
        sqlx::query("UPDATE orchestration_works SET state='queued',reason='connection_ready' WHERE owner_id=? AND work_id=?").bind(owner).bind(work).execute(&mut *tx).await?;
        events::bump_work(&mut tx,owner,work,"work_resumed",&json!({"connectionId":connection,"contextFingerprint":fingerprint,"task":c.payload.task,"state":"queued"}),&stamp(now())).await?;
        let v = command::receipt(
            &mut tx,
            owner,
            work,
            &c.command_id,
            digest,
            "resume",
            json!({"connectionId":connection,"state":"queued"}),
        )
        .await?;
        tx.commit().await?;
        Ok(v)
    }
}
