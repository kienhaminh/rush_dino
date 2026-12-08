use chrono::Utc;
use sqlx::{Row, SqliteConnection};

use rushdino_common::Result;

use crate::runtime::types::{
    RunDetail, RunKind, RunListFilter, RunPolicySnapshot, RunSnapshot, RunState,
};

use super::{events::event_insert, FieldUpdate, NewRunRecord, RunPatch, RunStore};

impl RunStore {
    pub async fn insert_run(&self, new_run: NewRunRecord) -> Result<RunSnapshot> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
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
        let mut connection =
            rushdino_common::timing::measure("run_read", "acquire", self.pool.acquire()).await?;
        let execute = rushdino_common::timing::Stage::new("run_read", "execute");
        let row = sqlx::query(
            r#"
            SELECT
              id, kind, state, source, session_id, conversation_id, title, input_text,
              output_text, provider, model, fallback_profile_id, queue_position, active_tool,
              policy_decision, approval_state, sandbox_state, effective_scope, reason, error,
              selected_skills_json,
              abort_requested, trace_id, parent_session_id, parent_run_id, created_at, started_at, completed_at, updated_at,
              summary, plan_json
            FROM runtime_runs
            WHERE id = ?1
            "#,
        )
        .bind(run_id)
        .fetch_optional(&mut *connection)
        .await?
        .ok_or_else(|| rushdino_common::AppError::NotFound(format!("run {run_id} not found")))?;
        execute.finish();
        drop(connection);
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
              summary, plan_json
            FROM runtime_runs
            WHERE (?1 IS NULL OR kind = ?1)
              AND (?2 IS NULL OR state = ?2)
              AND (?3 IS NULL OR source = ?3)
              AND (?4 IS NULL OR session_id = ?4)
              AND (?5 IS NULL OR conversation_id = ?5)
              AND ?7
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
        .bind(filter.reach.as_ref().is_none_or(|reach| reach.all))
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
        let mut tx = rushdino_common::timing::begin(&self.pool, "run_patch", true).await?;
        let snapshot = rushdino_common::timing::measure(
            "run_patch",
            "body",
            Self::patch_run_on(&mut tx, run_id, patch),
        )
        .await?;
        rushdino_common::timing::measure("run_patch", "commit", tx.commit()).await?;
        Ok(snapshot)
    }

    pub(crate) async fn patch_run_on(
        connection: &mut SqliteConnection,
        run_id: &str,
        mut patch: RunPatch,
    ) -> Result<RunSnapshot> {
        let row = sqlx::query("SELECT * FROM runtime_runs WHERE id=?")
            .bind(run_id)
            .fetch_one(&mut *connection)
            .await?;
        let mut current = map_run_row(row)?;
        if current.state.is_terminal() {
            return Ok(current);
        }
        if current.abort_requested && patch.state.is_some_and(RunState::is_terminal) {
            patch.state = Some(RunState::Aborted);
            patch.output_text = FieldUpdate::Clear;
            patch.event_type = Some("aborted".into());
            patch.event_message =
                Some("Run output was discarded because an abort was requested.".into());
        }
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
        .execute(&mut *connection)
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
            .execute(&mut *connection)
            .await?;
        }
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

    /// Replaces the step plan of a run that is still going. Returns `false` when the run is
    /// missing or already finished, so a late call cannot rewrite a closed run.
    pub async fn set_plan(
        &self,
        run_id: &str,
        plan: &[crate::runtime::RunPlanStep],
    ) -> Result<bool> {
        let raw = serde_json::to_string(plan).map_err(|error| {
            rushdino_common::AppError::Agent(format!("plan is invalid: {error}"))
        })?;
        let updated = sqlx::query(
            "UPDATE runtime_runs SET plan_json = ?1, updated_at = ?2 \
             WHERE id = ?3 AND state NOT IN ('completed','failed','aborted')",
        )
        .bind(raw)
        .bind(Utc::now().to_rfc3339())
        .bind(run_id)
        .execute(self.pool.as_ref())
        .await?;
        Ok(updated.rows_affected() > 0)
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
}

pub(crate) fn map_run_row(row: sqlx::sqlite::SqliteRow) -> Result<RunSnapshot> {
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
        plan: row
            .try_get::<Option<String>, _>("plan_json")
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default(),
    })
}
