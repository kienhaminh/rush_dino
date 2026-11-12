use std::sync::Arc;

use chrono::Utc;
use sqlx::{sqlite::SqliteArguments, Row, Sqlite, SqliteConnection, SqlitePool};
use uuid::Uuid;

use rushdino_common::Result;

use crate::runtime::types::{
    RunDetail, RunEventRecord, RunKind, RunListFilter, RunOriginMetadata, RunPolicySnapshot,
    RunSnapshot, RunState, PROJECT_SYNTHESIS_SOURCE,
};

#[derive(Debug, Clone)]
pub struct NewRunRecord {
    pub id: String,
    pub kind: RunKind,
    pub state: RunState,
    pub origin: RunOriginMetadata,
    pub session_id: Option<String>,
    pub conversation_id: Option<String>,
    pub title: String,
    pub input_text: Option<String>,
    pub provider: String,
    pub model: String,
    pub fallback_profile_id: Option<String>,
    pub queue_position: Option<i64>,
    pub policy: RunPolicySnapshot,
    pub trace_id: Option<String>,
    pub parent_session_id: Option<String>,
    pub parent_run_id: Option<String>,
    pub selected_skills: Vec<crate::skill_manager::LoadedSkill>,
}

#[derive(Debug, Clone, Default)]
pub enum FieldUpdate<T> {
    #[default]
    Keep,
    Set(T),
    Clear,
}

#[derive(Debug, Clone, Default)]
pub struct RunPatch {
    pub state: Option<RunState>,
    pub output_text: FieldUpdate<String>,
    pub queue_position: FieldUpdate<i64>,
    pub active_tool: FieldUpdate<String>,
    pub policy: Option<RunPolicySnapshot>,
    pub error: FieldUpdate<String>,
    pub abort_requested: Option<bool>,
    pub set_started_at: bool,
    pub set_completed_at: bool,
    pub event_type: Option<String>,
    pub event_message: Option<String>,
    pub event_tool_name: Option<String>,
}

pub struct RunStore {
    pub(crate) pool: Arc<SqlitePool>,
    /// Run reads left to fail as a transient database error.
    #[cfg(test)]
    pub(crate) failing_reads: std::sync::atomic::AtomicUsize,
}

/// A new reservation, an uncertain prior attempt, or an immutable admission receipt.
pub struct RunCommandAdmission {
    reserved: bool,
    receipt: Option<serde_json::Value>,
}

impl RunCommandAdmission {
    pub fn is_reserved(&self) -> bool {
        self.reserved
    }

    pub fn receipt(&self) -> Option<&serde_json::Value> {
        self.receipt.as_ref()
    }
}

impl RunStore {
    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self {
            pool,
            #[cfg(test)]
            failing_reads: Default::default(),
        }
    }

    pub(super) async fn lookup_run_command(
        &self,
        owner: &str,
        request_id: &str,
        digest: &str,
    ) -> Result<Option<RunCommandAdmission>> {
        let row = sqlx::query(
            "SELECT payload_digest, receipt_json FROM runtime_run_command_admissions \
             WHERE logical_owner=? AND request_id=?",
        )
        .bind(owner)
        .bind(request_id)
        .fetch_optional(self.pool.as_ref())
        .await?;
        row.map(|row| {
            if row.get::<String, _>("payload_digest") != digest {
                return Err(rushdino_common::AppError::Conflict(
                    "request_content_conflict".into(),
                ));
            }
            let receipt: Option<String> = row.get("receipt_json");
            Ok(RunCommandAdmission {
                reserved: false,
                // Corrupt or unfinished evidence is uncertain, never permission to retry.
                receipt: receipt.and_then(|json| serde_json::from_str(&json).ok()),
            })
        })
        .transpose()
    }

    pub(super) async fn reserve_run_command(
        &self,
        owner: &str,
        request_id: &str,
        digest: &str,
    ) -> Result<RunCommandAdmission> {
        let inserted = sqlx::query(
            "INSERT INTO runtime_run_command_admissions \
             (logical_owner,request_id,payload_digest,created_at) VALUES(?,?,?,?) \
             ON CONFLICT(logical_owner,request_id) DO NOTHING",
        )
        .bind(owner)
        .bind(request_id)
        .bind(digest)
        .bind(Utc::now().to_rfc3339())
        .execute(self.pool.as_ref())
        .await?;
        if inserted.rows_affected() == 1 {
            return Ok(RunCommandAdmission {
                reserved: true,
                receipt: None,
            });
        }
        self.lookup_run_command(owner, request_id, digest)
            .await?
            .ok_or_else(|| {
                rushdino_common::AppError::Agent("run admission reservation disappeared".into())
            })
    }

    pub(super) async fn complete_run_command(
        &self,
        owner: &str,
        request_id: &str,
        digest: &str,
        run_id: &str,
        receipt: &serde_json::Value,
    ) -> Result<()> {
        let updated = sqlx::query(
            "UPDATE runtime_run_command_admissions SET run_id=?,receipt_json=?,completed_at=? \
             WHERE logical_owner=? AND request_id=? AND payload_digest=? AND receipt_json IS NULL",
        )
        .bind(run_id)
        .bind(receipt.to_string())
        .bind(Utc::now().to_rfc3339())
        .bind(owner)
        .bind(request_id)
        .bind(digest)
        .execute(self.pool.as_ref())
        .await?;
        if updated.rows_affected() != 1 {
            return Err(rushdino_common::AppError::Conflict(
                "run admission receipt cannot be replaced".into(),
            ));
        }
        Ok(())
    }

    pub(super) async fn has_live_conversation_run(&self, conversation_id: &str) -> Result<bool> {
        Ok(sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM runtime_runs WHERE conversation_id = ?1 \
             AND state NOT IN ('completed', 'failed', 'aborted'))",
        )
        .bind(conversation_id)
        .fetch_one(self.pool.as_ref())
        .await?)
    }

    /// Fails the runs created before `booted_at` that never reached a terminal state.
    pub async fn reconcile_incomplete_runs(&self, booted_at: &str) -> Result<()> {
        let now = Utc::now().to_rfc3339();

        // Collect IDs of non-terminal runs before the batch update (for event insertion).
        let stale_ids: Vec<String> = sqlx::query(
            "SELECT id FROM runtime_runs WHERE state NOT IN ('completed', 'failed', 'aborted') \
             AND created_at < ?1 AND COALESCE(source,'') != ?2 AND NOT EXISTS (SELECT 1 FROM project_requests p WHERE p.run_id=runtime_runs.id) AND NOT EXISTS (SELECT 1 FROM approval_checkpoints a WHERE a.run_id=runtime_runs.id AND a.state IN ('pending','answered')) AND NOT EXISTS (SELECT 1 FROM approval_requests q WHERE q.run_id=runtime_runs.id AND q.state IN ('pending','answered')) AND NOT EXISTS (SELECT 1 FROM turn_checkpoints t WHERE t.run_id=runtime_runs.id) AND NOT EXISTS (WITH RECURSIVE frames(frame) AS (SELECT a.checkpoint_json FROM approval_checkpoints a JOIN runtime_runs r ON r.id=a.run_id WHERE a.state IN ('pending','answered') AND r.state NOT IN ('completed','failed','aborted') UNION ALL SELECT t.checkpoint_json FROM turn_checkpoints t JOIN runtime_runs r ON r.id=t.run_id WHERE r.state NOT IN ('completed','failed','aborted') UNION ALL SELECT child.value FROM frames,json_each(frames.frame,'$.react.children') child WHERE child.type='object') SELECT 1 FROM frames WHERE json_extract(frame,'$.metadata.child_run_id')=runtime_runs.id) LIMIT 500",
        )
        .bind(booted_at)
        .bind(PROJECT_SYNTHESIS_SOURCE)
        .fetch_all(self.pool.as_ref())
        .await?
        .into_iter()
        .map(|row| row.get::<String, _>("id"))
        .collect();

        if stale_ids.is_empty() {
            return Ok(());
        }

        // Single batch UPDATE — no per-row round-trips.
        sqlx::query(
            r#"
            UPDATE runtime_runs
            SET state        = 'failed',
                error        = 'server restarted before the run reached a terminal state',
                reason       = 'server restarted before the run reached a terminal state',
                started_at   = COALESCE(started_at, ?1),
                completed_at = ?1,
                updated_at   = ?1
            WHERE state NOT IN ('completed', 'failed', 'aborted') AND created_at < ?2
              AND COALESCE(source,'') != ?3 AND NOT EXISTS (SELECT 1 FROM project_requests p WHERE p.run_id=runtime_runs.id)
              AND NOT EXISTS (SELECT 1 FROM approval_checkpoints a WHERE a.run_id=runtime_runs.id AND a.state IN ('pending','answered')) AND NOT EXISTS (SELECT 1 FROM approval_requests q WHERE q.run_id=runtime_runs.id AND q.state IN ('pending','answered')) AND NOT EXISTS (SELECT 1 FROM turn_checkpoints t WHERE t.run_id=runtime_runs.id) AND NOT EXISTS (WITH RECURSIVE frames(frame) AS (SELECT a.checkpoint_json FROM approval_checkpoints a JOIN runtime_runs r ON r.id=a.run_id WHERE a.state IN ('pending','answered') AND r.state NOT IN ('completed','failed','aborted') UNION ALL SELECT t.checkpoint_json FROM turn_checkpoints t JOIN runtime_runs r ON r.id=t.run_id WHERE r.state NOT IN ('completed','failed','aborted') UNION ALL SELECT child.value FROM frames,json_each(frames.frame,'$.react.children') child WHERE child.type='object') SELECT 1 FROM frames WHERE json_extract(frame,'$.metadata.child_run_id')=runtime_runs.id)
            "#,
        )
        .bind(&now)
        .bind(booted_at)
        .bind(PROJECT_SYNTHESIS_SOURCE)
        .execute(self.pool.as_ref())
        .await?;

        // Insert reconciliation events (one per stale run).
        let policy = RunPolicySnapshot::default();
        for id in &stale_ids {
            self.insert_event(
                id,
                "reconciled_after_restart",
                Some(RunState::Failed),
                None,
                Some("Run was marked failed after server restart to clear stale state.".to_owned()),
                &policy,
            )
            .await?;
        }

        Ok(())
    }

    pub async fn insert_run(&self, new_run: NewRunRecord) -> Result<RunSnapshot> {
        let mut tx = self.pool.begin().await?;
        Self::insert_run_in(&mut tx, &new_run).await?;
        tx.commit().await?;
        self.get_run(&new_run.id).await
    }

    /// Writes the run and its `queued` event on the caller's connection.
    pub async fn insert_run_in(conn: &mut SqliteConnection, new_run: &NewRunRecord) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            r#"
            INSERT INTO runtime_runs (
              id, kind, state, source, session_id, conversation_id, title, input_text,
              output_text, provider, model, fallback_profile_id, queue_position, active_tool,
              policy_decision, approval_state, sandbox_state, effective_scope, reason, error,
              selected_skills_json,
              abort_requested, trace_id, parent_session_id, parent_run_id, created_at, started_at, completed_at, updated_at
            ) VALUES (
              ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8,
              NULL, ?9, ?10, ?11, ?12, NULL,
              ?13, ?14, ?15, ?16, ?17, NULL, ?18,
              0, ?19, ?20, ?21, ?22, NULL, NULL, ?22
            )
            "#,
        )
        .bind(&new_run.id)
        .bind(new_run.kind.as_str())
        .bind(new_run.state.as_str())
        .bind(&new_run.origin.source)
        .bind(&new_run.session_id)
        .bind(&new_run.conversation_id)
        .bind(&new_run.title)
        .bind(&new_run.input_text)
        .bind(&new_run.provider)
        .bind(&new_run.model)
        .bind(&new_run.fallback_profile_id)
        .bind(new_run.queue_position)
        .bind(&new_run.policy.decision)
        .bind(&new_run.policy.approval_state)
        .bind(&new_run.policy.sandbox_state)
        .bind(&new_run.policy.effective_scope)
        .bind(&new_run.policy.reason)
        .bind(serde_json::to_string(&new_run.selected_skills).map_err(|error| {
            rushdino_common::AppError::Agent(format!("failed to encode selected skill snapshots: {error}"))
        })?)
        .bind(&new_run.trace_id)
        .bind(&new_run.parent_session_id)
        .bind(&new_run.parent_run_id)
        .bind(&now)
        .execute(&mut *conn)
        .await?;
        event_insert(
            &new_run.id,
            "queued",
            Some(new_run.state),
            None,
            Some("Run registered in the runtime queue.".to_owned()),
            &new_run.policy,
        )
        .execute(&mut *conn)
        .await?;
        Ok(())
    }

    pub async fn get_run(&self, run_id: &str) -> Result<RunSnapshot> {
        #[cfg(test)]
        {
            use std::sync::atomic::Ordering::SeqCst;
            let mut left = self.failing_reads.load(SeqCst);
            while let Some(next) = left.checked_sub(1) {
                match self
                    .failing_reads
                    .compare_exchange_weak(left, next, SeqCst, SeqCst)
                {
                    Ok(_) => return Err(sqlx::Error::PoolTimedOut.into()),
                    Err(current) => left = current,
                }
            }
        }
        let row = sqlx::query(
            r#"
            SELECT
              id, kind, state, source, session_id, conversation_id, title, input_text,
              output_text, provider, model, fallback_profile_id, queue_position, active_tool,
              policy_decision, approval_state, sandbox_state, effective_scope, reason, error,
              selected_skills_json,
              abort_requested, trace_id, parent_session_id, parent_run_id, created_at, started_at, completed_at, updated_at,
              summary
            FROM runtime_runs
            WHERE id = ?1
            "#,
        )
        .bind(run_id)
        .fetch_one(self.pool.as_ref())
        .await?;

        map_run_row(row)
    }

    pub async fn list_runs(&self, filter: RunListFilter) -> Result<Vec<RunSnapshot>> {
        let rows = sqlx::query(
            r#"
            SELECT
              id, kind, state, source, session_id, conversation_id, title, input_text,
              output_text, provider, model, fallback_profile_id, queue_position, active_tool,
              policy_decision, approval_state, sandbox_state, effective_scope, reason, error,
              selected_skills_json,
              abort_requested, trace_id, parent_session_id, parent_run_id, created_at, started_at, completed_at, updated_at,
              summary
            FROM runtime_runs
            WHERE (?1 IS NULL OR kind = ?1)
              AND (?2 IS NULL OR state = ?2)
              AND (?3 IS NULL OR source = ?3)
              AND (?4 IS NULL OR session_id = ?4)
              AND (?5 IS NULL OR conversation_id = ?5)
              AND (?7 = 0 OR (
                SELECT (?8 IS NOT NULL AND project = ?8) OR (?9 = 1 AND project IS NULL)
                FROM (SELECT CASE
                  WHEN EXISTS (SELECT 1 FROM conversations c WHERE c.id = runtime_runs.conversation_id)
                  THEN (SELECT c.project_id FROM conversations c WHERE c.id = runtime_runs.conversation_id)
                  ELSE (SELECT c.project_id FROM conversations c WHERE c.id = runtime_runs.session_id)
                END AS project)
              ))
            ORDER BY created_at DESC
            LIMIT ?6
            "#,
        )
        .bind(filter.kind.map(|kind| kind.as_str()))
        .bind(filter.state.map(|state| state.as_str()))
        .bind(filter.source)
        .bind(filter.session_id)
        .bind(filter.conversation_id)
        .bind(filter.limit.max(1))
        .bind(filter.reach.as_ref().is_some_and(|reach| !reach.all))
        .bind(filter.reach.as_ref().and_then(|reach| reach.project.clone()))
        .bind(filter.reach.as_ref().is_some_and(|reach| reach.general))
        .fetch_all(self.pool.as_ref())
        .await?;

        rows.into_iter().map(map_run_row).collect()
    }

    pub async fn get_selected_skills(
        &self,
        run_id: &str,
    ) -> Result<Vec<crate::skill_manager::LoadedSkill>> {
        let encoded: String =
            sqlx::query_scalar("SELECT selected_skills_json FROM runtime_runs WHERE id=?")
                .bind(run_id)
                .fetch_one(self.pool.as_ref())
                .await?;
        serde_json::from_str(&encoded).map_err(|error| {
            rushdino_common::AppError::Agent(format!(
                "run {run_id} has an invalid selected-skill snapshot: {error}"
            ))
        })
    }

    pub async fn list_events(&self, run_id: &str, limit: i64) -> Result<Vec<RunEventRecord>> {
        let rows = sqlx::query(
            r#"
            SELECT
              id, run_id, event_type, state, tool_name, message,
              policy_decision, approval_state, sandbox_state, effective_scope, reason, created_at
            FROM runtime_run_events
            WHERE run_id = ?1
            ORDER BY created_at DESC, id DESC
            LIMIT ?2
            "#,
        )
        .bind(run_id)
        .bind(limit.max(1))
        .fetch_all(self.pool.as_ref())
        .await?;

        rows.into_iter().map(map_event_row).collect()
    }

    pub async fn get_run_detail(&self, run_id: &str, event_limit: i64) -> Result<RunDetail> {
        let snapshot = self.get_run(run_id).await?;
        let events = self.list_events(run_id, event_limit).await?;
        Ok(RunDetail { snapshot, events })
    }

    /// Sets each run's queue position in one transaction; returns the ids whose rows exist.
    pub async fn set_queue_positions(&self, positions: &[(String, i64)]) -> Result<Vec<String>> {
        if positions.is_empty() {
            return Ok(Vec::new());
        }
        let now = Utc::now().to_rfc3339();
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let mut updated = Vec::new();
        for (run_id, position) in positions {
            let result = sqlx::query(
                "UPDATE runtime_runs SET queue_position = ?1, updated_at = ?2 WHERE id = ?3",
            )
            .bind(position)
            .bind(&now)
            .bind(run_id)
            .execute(&mut *tx)
            .await?;
            if result.rows_affected() == 1 {
                updated.push(run_id.clone());
            }
        }
        tx.commit().await?;
        Ok(updated)
    }

    pub async fn patch_run(&self, run_id: &str, patch: RunPatch) -> Result<RunSnapshot> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query("SELECT * FROM runtime_runs WHERE id=?")
            .bind(run_id)
            .fetch_one(&mut *tx)
            .await?;
        let mut current = map_run_row(row)?;
        let now = Utc::now().to_rfc3339();

        if let Some(state) = patch.state {
            current.state = state;
        }
        match patch.output_text {
            FieldUpdate::Keep => {}
            FieldUpdate::Set(value) => current.output_text = Some(value),
            FieldUpdate::Clear => current.output_text = None,
        }
        match patch.queue_position {
            FieldUpdate::Keep => {}
            FieldUpdate::Set(value) => current.queue_position = Some(value),
            FieldUpdate::Clear => current.queue_position = None,
        }
        match patch.active_tool {
            FieldUpdate::Keep => {}
            FieldUpdate::Set(value) => current.active_tool = Some(value),
            FieldUpdate::Clear => current.active_tool = None,
        }
        match patch.error {
            FieldUpdate::Keep => {}
            FieldUpdate::Set(value) => current.error = Some(value),
            FieldUpdate::Clear => current.error = None,
        }
        if let Some(policy) = patch.policy {
            current.policy = policy;
        }
        if let Some(abort_requested) = patch.abort_requested {
            current.abort_requested = abort_requested;
        }
        if patch.set_started_at && current.started_at.is_none() {
            current.started_at = Some(now.clone());
        }
        if patch.set_completed_at {
            if current.started_at.is_none() {
                current.started_at = Some(now.clone());
            }
            current.completed_at = Some(now.clone());
        }
        current.updated_at = now;

        sqlx::query(
            r#"
            UPDATE runtime_runs
            SET
              state = ?2,
              output_text = ?3,
              queue_position = ?4,
              active_tool = ?5,
              policy_decision = ?6,
              approval_state = ?7,
              sandbox_state = ?8,
              effective_scope = ?9,
              reason = ?10,
              error = ?11,
              abort_requested = ?12,
              started_at = ?13,
              completed_at = ?14,
              updated_at = ?15
            WHERE id = ?1
            "#,
        )
        .bind(&current.id)
        .bind(current.state.as_str())
        .bind(&current.output_text)
        .bind(current.queue_position)
        .bind(&current.active_tool)
        .bind(&current.policy.decision)
        .bind(&current.policy.approval_state)
        .bind(&current.policy.sandbox_state)
        .bind(&current.policy.effective_scope)
        .bind(&current.policy.reason)
        .bind(&current.error)
        .bind(i64::from(current.abort_requested))
        .bind(&current.started_at)
        .bind(&current.completed_at)
        .bind(&current.updated_at)
        .execute(&mut *tx)
        .await?;

        if let Some(event_type) = patch.event_type {
            event_insert(
                &current.id,
                &event_type,
                Some(current.state),
                patch.event_tool_name,
                patch.event_message,
                &current.policy,
            )
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(current)
    }

    /// Ends a still-queued run as failed, or aborted if an abort was
    /// requested, without reading it first; false when no queued row matched.
    pub async fn fail_queued_run(&self, run_id: &str, error: &str) -> Result<bool> {
        let now = Utc::now().to_rfc3339();
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let state: Option<String> = sqlx::query_scalar(
            "UPDATE runtime_runs \
             SET state = CASE WHEN abort_requested THEN 'aborted' ELSE 'failed' END, \
                 error = ?2, queue_position = NULL, active_tool = NULL, \
                 started_at = COALESCE(started_at, ?3), completed_at = ?3, updated_at = ?3 \
             WHERE id = ?1 AND state = 'queued' \
             RETURNING state",
        )
        .bind(run_id)
        .bind(error)
        .bind(&now)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(state) = state else {
            return Ok(false);
        };
        let state = RunState::parse(&state)?;
        let (event_type, message) = if state == RunState::Aborted {
            (
                "aborted",
                "Run was aborted before the failing work was committed.",
            )
        } else {
            ("failed", error)
        };
        event_insert(
            run_id,
            event_type,
            Some(state),
            None,
            Some(message.to_owned()),
            &RunPolicySnapshot::default(),
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(true)
    }

    async fn insert_event(
        &self,
        run_id: &str,
        event_type: &str,
        state: Option<RunState>,
        tool_name: Option<String>,
        message: Option<String>,
        policy: &RunPolicySnapshot,
    ) -> Result<()> {
        event_insert(run_id, event_type, state, tool_name, message, policy)
            .execute(self.pool.as_ref())
            .await?;
        Ok(())
    }

    /// Stores the short title that describes what a finished run did.
    pub async fn set_summary(&self, run_id: &str, summary: &str) -> Result<()> {
        sqlx::query("UPDATE runtime_runs SET summary = ?1 WHERE id = ?2")
            .bind(summary)
            .bind(run_id)
            .execute(self.pool.as_ref())
            .await?;
        Ok(())
    }

    /// Reset ordinary run history, retaining unresolved/invalid managed evidence and
    /// unfinished Project synthesis. Retained ordinary workers are aborted, not revived;
    /// their ids are returned too so the caller drops any held queue jobs.
    /// Retained run input/output and events remain visible in run history even though
    /// the conversation transcript is cleared separately by the reset caller.
    pub async fn delete_by_conversation_id(&self, conversation_id: &str) -> Result<Vec<String>> {
        // Invalid evidence is retained conservatively; JSON functions only see valid
        // objects because CASE short-circuits malformed documents and scalar entries.
        let evidence = r#"SELECT 1 FROM turn_checkpoints t WHERE t.run_id=runtime_runs.id AND
            (t.run_id IN (SELECT value FROM json_each(?2)) OR
            CASE WHEN json_valid(t.checkpoint_json)=0 THEN 1
                 WHEN json_type(t.checkpoint_json)!='object' THEN 1
                 WHEN json_type(t.checkpoint_json,'$.managed_commands') IS NULL THEN 0
                 WHEN json_type(t.checkpoint_json,'$.managed_commands')!='array' THEN 1
                 ELSE EXISTS (SELECT 1 FROM json_each(t.checkpoint_json,'$.managed_commands') e
                     WHERE CASE WHEN e.type!='object' THEN 1 ELSE
                         COALESCE(json_extract(e.value,'$.status'),'') NOT IN ('succeeded','failed')
                         END)
            END)"#;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let rows = sqlx::query("SELECT t.run_id,t.checkpoint_json FROM turn_checkpoints t JOIN runtime_runs r ON r.id=t.run_id WHERE r.conversation_id=?")
            .bind(conversation_id).fetch_all(&mut *tx).await?;
        let invalid: Vec<String> = rows
            .into_iter()
            .filter_map(|row| {
                let id: String = row.get("run_id");
                let valid = serde_json::from_str::<serde_json::Value>(row.get("checkpoint_json"))
                    .ok()
                    .is_some_and(|frame| {
                        crate::managed_commands::unresolved_checkpoint(&id, &frame).is_ok()
                    });
                (!valid).then_some(id)
            })
            .collect();
        let invalid = serde_json::json!(invalid).to_string();
        let retained: Vec<String> = sqlx::query_scalar(&format!(
            "SELECT id FROM runtime_runs WHERE conversation_id=?1 AND EXISTS ({evidence}) \
             AND NOT (COALESCE(source,'')=?3 AND state NOT IN ('completed','failed','aborted'))"
        ))
        .bind(conversation_id)
        .bind(&invalid)
        .bind(PROJECT_SYNTHESIS_SOURCE)
        .fetch_all(&mut *tx)
        .await?;
        let now = Utc::now().to_rfc3339();
        let retired: Vec<String> = sqlx::query_scalar(&format!(
            "UPDATE runtime_runs SET state='aborted',abort_requested=1,queue_position=NULL,active_tool=NULL,completed_at=?4,updated_at=?4 \
             WHERE conversation_id=?1 AND state NOT IN ('completed','failed','aborted') \
             AND COALESCE(source,'')!=?3 AND EXISTS ({evidence}) RETURNING id"
        ))
        .bind(conversation_id).bind(&invalid).bind(PROJECT_SYNTHESIS_SOURCE).bind(now)
        .fetch_all(&mut *tx).await?;
        let mut cleared: Vec<String> = sqlx::query_scalar(&format!(
            "DELETE FROM runtime_runs WHERE conversation_id=?1 \
             AND NOT (COALESCE(source,'')=?3 AND state NOT IN ('completed','failed','aborted')) \
             AND NOT EXISTS ({evidence}) RETURNING id"
        ))
        .bind(conversation_id)
        .bind(&invalid)
        .bind(PROJECT_SYNTHESIS_SOURCE)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        cleared.extend(retired);
        let checkpoints =
            crate::approval_checkpoint::ApprovalCheckpointStore::new(self.pool.clone());
        for run_id in retained {
            if checkpoints.delete_chain(&run_id).await.is_err() {
                tracing::warn!(%run_id, "reset retained invalid managed command evidence unchanged");
            }
        }
        Ok(cleared)
    }
}

fn map_run_row(row: sqlx::sqlite::SqliteRow) -> Result<RunSnapshot> {
    let selected_skills: Vec<crate::runtime::SelectedSkillProvenance> = serde_json::from_str(
        row.try_get::<String, _>("selected_skills_json")?.as_str(),
    )
    .map_err(|error| {
        rushdino_common::AppError::Agent(format!(
            "run selected-skill provenance is invalid: {error}"
        ))
    })?;
    Ok(RunSnapshot {
        id: row.get("id"),
        kind: RunKind::parse(row.get::<String, _>("kind").as_str())?,
        state: RunState::parse(row.get::<String, _>("state").as_str())?,
        source: row.get("source"),
        session_id: row.get("session_id"),
        conversation_id: row.get("conversation_id"),
        title: row.get("title"),
        input_text: row.get("input_text"),
        output_text: row.get("output_text"),
        provider: row.get("provider"),
        model: row.get("model"),
        fallback_profile_id: row.get("fallback_profile_id"),
        queue_position: row.get("queue_position"),
        active_tool: row.get("active_tool"),
        abort_requested: row.get::<i64, _>("abort_requested") != 0,
        policy: RunPolicySnapshot {
            decision: row.get("policy_decision"),
            approval_state: row.get("approval_state"),
            sandbox_state: row.get("sandbox_state"),
            effective_scope: row.get("effective_scope"),
            reason: row.get("reason"),
        },
        error: row.get("error"),
        trace_id: row.get("trace_id"),
        created_at: row.get("created_at"),
        started_at: row.get("started_at"),
        completed_at: row.get("completed_at"),
        updated_at: row.get("updated_at"),
        parent_session_id: row.try_get("parent_session_id").ok().flatten(),
        parent_run_id: row.try_get("parent_run_id").ok().flatten(),
        parent_title: row.try_get("parent_title").ok().flatten(),
        summary: row.try_get("summary").ok().flatten(),
        selected_skills,
    })
}

fn map_event_row(row: sqlx::sqlite::SqliteRow) -> Result<RunEventRecord> {
    Ok(RunEventRecord {
        id: row.get("id"),
        run_id: row.get("run_id"),
        event_type: row.get("event_type"),
        state: row
            .get::<Option<String>, _>("state")
            .map(|value| RunState::parse(&value))
            .transpose()?,
        tool_name: row.get("tool_name"),
        message: row.get("message"),
        policy: RunPolicySnapshot {
            decision: row.get("policy_decision"),
            approval_state: row.get("approval_state"),
            sandbox_state: row.get("sandbox_state"),
            effective_scope: row.get("effective_scope"),
            reason: row.get("reason"),
        },
        created_at: row.get("created_at"),
    })
}

fn event_insert<'q>(
    run_id: &'q str,
    event_type: &'q str,
    state: Option<RunState>,
    tool_name: Option<String>,
    message: Option<String>,
    policy: &'q RunPolicySnapshot,
) -> sqlx::query::Query<'q, Sqlite, SqliteArguments<'q>> {
    sqlx::query(
        r#"
        INSERT INTO runtime_run_events (
          id, run_id, event_type, state, tool_name, message,
          policy_decision, approval_state, sandbox_state, effective_scope, reason, created_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
        "#,
    )
    .bind(Uuid::new_v4().to_string())
    .bind(run_id)
    .bind(event_type)
    .bind(state.map(|value| value.as_str().to_owned()))
    .bind(tool_name)
    .bind(message)
    .bind(&policy.decision)
    .bind(&policy.approval_state)
    .bind(&policy.sandbox_state)
    .bind(&policy.effective_scope)
    .bind(&policy.reason)
    .bind(Utc::now().to_rfc3339())
}

#[cfg(test)]
#[path = "store_recovery_tests.rs"]
mod recovery_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use rushdino_common::db::run_migrations;
    use sqlx::SqlitePool;

    #[tokio::test]
    async fn insert_run_persists_trace_id() {
        let pool = SqlitePool::connect(":memory:").await.expect("memory db");
        run_migrations(&pool).await.expect("migrations");
        let store = RunStore::new(Arc::new(pool));

        let trace_id = Uuid::new_v4().to_string();

        let record = NewRunRecord {
            id: Uuid::new_v4().to_string(),
            kind: RunKind::Assistant,
            state: RunState::Queued,
            origin: RunOriginMetadata::default(),
            session_id: Some("session-test".to_owned()),
            conversation_id: Some("conv-test".to_owned()),
            title: "Test Run".to_owned(),
            input_text: Some("test input".to_owned()),
            provider: "openai".to_owned(),
            model: "gpt-5".to_owned(),
            fallback_profile_id: None,
            queue_position: None,
            policy: RunPolicySnapshot::default(),
            trace_id: Some(trace_id.clone()),
            parent_session_id: None,
            parent_run_id: None,
            selected_skills: vec![],
        };

        let snapshot = store.insert_run(record).await.expect("insert run");
        assert_eq!(snapshot.trace_id, Some(trace_id));
    }
}
