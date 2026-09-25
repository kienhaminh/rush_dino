//! A coder uses the same global invocation slot and Work ledger as probes/planning.
use super::{
    cancellation, decode, events, ledger, now, stamp, ReservationRequest, StoreError, WorkStore,
};
use crate::orchestration::candidate_workspace::WorkspaceRecord;
use chrono::{DateTime, Duration, Utc};
use rushdino_common::orchestration::{command_digest, PlanNode};
use serde_json::{json, Value};
use sqlx::Row;

pub(in crate::orchestration) struct CodingLaunch {
    pub attempt_id: String,
    pub deadline: DateTime<Utc>,
    pub token_limit: u64,
    pub input: Vec<u8>,
}

pub(in crate::orchestration) struct CodingAdmission<'a> {
    pub owner: &'a str,
    pub work: &'a str,
    pub revision: &'a str,
    pub run: &'a str,
    pub node: &'a PlanNode,
    pub connection: &'a str,
    pub fingerprint: &'a str,
    pub evidence: &'a [String],
    pub workspace: &'a WorkspaceRecord,
    pub input: Value,
    pub timeout_ms: u64,
    pub token_limit: u64,
}

impl WorkStore {
    pub async fn coding_queue(&self) -> Result<Vec<(String, String)>, StoreError> {
        Ok(sqlx::query_as("SELECT owner_id,work_id FROM orchestration_works w WHERE EXISTS(SELECT 1 FROM orchestration_revisions r WHERE r.revision_id=w.revision_id) AND (state='queued' OR (state='waiting_for_connection' AND reason='code_connection_not_ready')) AND NOT EXISTS(SELECT 1 FROM orchestration_coding_attempts a WHERE a.run_id=w.run_id) AND NOT EXISTS(SELECT 1 FROM orchestration_cancellations c WHERE c.work_id=w.work_id) ORDER BY created_at,work_id LIMIT 32")
            .fetch_all(&self.pool).await?)
    }

    pub async fn coding_plan(&self, owner: &str, work: &str) -> Result<Value, StoreError> {
        let raw: String = sqlx::query_scalar("SELECT r.plan_json FROM orchestration_revisions r JOIN orchestration_works w ON w.revision_id=r.revision_id WHERE w.owner_id=? AND w.work_id=?")
            .bind(owner).bind(work).fetch_one(&self.pool).await?;
        decode(raw, "coding plan")
    }

    pub async fn coding_workspace(&self, run: &str) -> Result<Option<WorkspaceRecord>, StoreError> {
        let raw: Option<String> =
            sqlx::query_scalar("SELECT record_json FROM orchestration_worktrees WHERE run_id=?")
                .bind(run)
                .fetch_optional(&self.pool)
                .await?;
        raw.map(|raw| decode(raw, "worktree record")).transpose()
    }

    pub async fn register_coding_workspace(
        &self,
        owner: &str,
        work: &str,
        run: &str,
        record: &WorkspaceRecord,
    ) -> Result<(), StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let encoded =
            serde_json::to_string(record).map_err(|_| StoreError::Corrupt("worktree record"))?;
        let changed = sqlx::query("INSERT INTO orchestration_worktrees(run_id,owner_id,work_id,record_json,created_at) VALUES(?,?,?,?,?) ON CONFLICT(run_id) DO NOTHING")
            .bind(run).bind(owner).bind(work).bind(&encoded).bind(stamp(now())).execute(&mut *tx).await?;
        let stored: String = sqlx::query_scalar("SELECT record_json FROM orchestration_worktrees WHERE run_id=? AND owner_id=? AND work_id=?")
            .bind(run).bind(owner).bind(work).fetch_one(&mut *tx).await?;
        if stored != encoded {
            return Err(StoreError::Conflict("worktree_identity_conflict"));
        }
        if changed.rows_affected() == 1 {
            events::bump_work(
                &mut tx,
                owner,
                work,
                "worktree_registered",
                &json!({"runId":run,"workspace":record}),
                &stamp(now()),
            )
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn hold_coding(
        &self,
        owner: &str,
        work: &str,
        state: &str,
        reason: &str,
    ) -> Result<(), StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let changed = sqlx::query("UPDATE orchestration_works SET state=?,reason=? WHERE owner_id=? AND work_id=? AND revision_id IS NOT NULL AND (state='queued' OR (state='waiting_for_connection' AND reason='code_connection_not_ready')) AND (state<>? OR reason<>?)")
            .bind(state).bind(reason).bind(owner).bind(work).bind(state).bind(reason).execute(&mut *tx).await?;
        if changed.rows_affected() == 1 {
            events::bump_work(
                &mut tx,
                owner,
                work,
                "coding_held",
                &json!({"state":state,"reason":reason}),
                &stamp(now()),
            )
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn admit_coding(&self, a: CodingAdmission<'_>) -> Result<CodingLaunch, StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query("SELECT state,reason,revision_id,run_id FROM orchestration_works WHERE owner_id=? AND work_id=?")
            .bind(a.owner).bind(a.work).fetch_one(&mut *tx).await?;
        let state: String = row.try_get("state")?;
        if !(state == "queued"
            || (state == "waiting_for_connection"
                && row.try_get::<String, _>("reason")? == "code_connection_not_ready"))
            || row.try_get::<Option<String>, _>("revision_id")?.as_deref() != Some(a.revision)
            || row.try_get::<Option<String>, _>("run_id")?.as_deref() != Some(a.run)
            || cancellation::fenced_tx(&mut tx, a.owner, a.work).await?
        {
            return Err(StoreError::Conflict("coding_state_changed"));
        }
        let unresolved:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM orchestration_invocations WHERE state IN ('launch_intent','running','unknown'))").fetch_one(&mut *tx).await?;
        if unresolved {
            return Err(StoreError::Conflict("invocation_unresolved"));
        }
        if a.evidence.len() != 6 {
            return Err(StoreError::Conflict("connection_evidence_stale"));
        }
        for id in a.evidence {
            let fresh:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM orchestration_invocations WHERE invocation_id=? AND owner_id=? AND work_id=? AND connection_id=? AND context_fingerprint=? AND task='code' AND state='completed' AND expires_at>?)")
                .bind(id).bind(a.owner).bind(a.work).bind(a.connection).bind(a.fingerprint).bind(stamp(now())).fetch_one(&mut *tx).await?;
            if !fresh {
                return Err(StoreError::Conflict("connection_evidence_stale"));
            }
        }
        let id = uuid::Uuid::new_v4().to_string();
        let reservation = ledger::reserve_tx(
            &mut tx,
            a.owner,
            a.work,
            &ReservationRequest {
                reservation_id: id.clone(),
                kind: "coding".into(),
                tokens: a.token_limit,
                estimated_cost_usd: Some(0.0),
                process_slots: 1,
                planning: false,
                deadline: Utc::now()
                    + Duration::milliseconds(
                        a.timeout_ms
                            .min(a.node.timeout_seconds.saturating_mul(1000))
                            as i64,
                    ),
            },
        )
        .await?;
        let mut input = a.input;
        input["attemptId"] = json!(id);
        input["workspaceRoot"] = json!(a.workspace.path);
        input["limits"] =
            json!({"tokenLimit":a.token_limit,"deadline":stamp(reservation.deadline)});
        let digest = command_digest("coder_input_v1", &input)
            .map_err(|_| StoreError::Corrupt("coder input"))?;
        let encoded = input.to_string();
        let at = stamp(now());
        sqlx::query("INSERT INTO orchestration_invocations(invocation_id,owner_id,work_id,command_id,connection_id,class,task,context_fingerprint,requested_model,state,created_at,expires_at) VALUES(?,?,?,?,?,'coding','code',?,?,'launch_intent',?,?)")
            .bind(&id).bind(a.owner).bind(a.work).bind(format!("coding:{id}")).bind(a.connection).bind(a.fingerprint).bind(&a.node.requirements.model).bind(&at).bind(stamp(reservation.deadline)).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO orchestration_coding_attempts(attempt_id,owner_id,work_id,revision_id,run_id,node_id,connection_id,context_fingerprint,evidence_ids_json,input_json,input_digest,token_limit,state,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,'pending',?,?)")
            .bind(&id).bind(a.owner).bind(a.work).bind(a.revision).bind(a.run).bind(&a.node.id).bind(a.connection).bind(a.fingerprint).bind(json!(a.evidence).to_string()).bind(&encoded).bind(&digest).bind(a.token_limit as i64).bind(&at).bind(&at).execute(&mut *tx).await?;
        sqlx::query("UPDATE orchestration_works SET state='executing',reason='coding' WHERE owner_id=? AND work_id=?").bind(a.owner).bind(a.work).execute(&mut *tx).await?;
        sqlx::query("UPDATE orchestration_runs SET state='executing',updated_at=? WHERE run_id=?")
            .bind(&at)
            .bind(a.run)
            .execute(&mut *tx)
            .await?;
        events::bump_work(&mut tx,a.owner,a.work,"coding_attempt_intent",&json!({"attemptId":id,"revisionId":a.revision,"runId":a.run,"nodeId":a.node.id,"inputDigest":digest,"synthetic":true}),&at).await?;
        tx.commit().await?;
        Ok(CodingLaunch {
            attempt_id: id,
            deadline: reservation.deadline,
            token_limit: a.token_limit,
            input: encoded.into_bytes(),
        })
    }
}
