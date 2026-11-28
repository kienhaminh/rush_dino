use chrono::Utc;
use sqlx::Row;

use rushdino_common::Result;

use crate::runtime::types::{RunPolicySnapshot, RunState};

use super::RunStore;

impl RunStore {
    pub(crate) async fn has_live_conversation_run(&self, conversation_id: &str) -> Result<bool> {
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
             AND created_at < ?1 AND NOT EXISTS (SELECT 1 FROM approval_checkpoints a WHERE a.run_id=runtime_runs.id AND a.state IN ('pending','answered')) AND NOT EXISTS (SELECT 1 FROM approval_requests q WHERE q.run_id=runtime_runs.id AND q.state IN ('pending','answered')) AND NOT EXISTS (SELECT 1 FROM turn_checkpoints t WHERE t.run_id=runtime_runs.id) AND NOT EXISTS (WITH RECURSIVE frames(frame) AS (SELECT a.checkpoint_json FROM approval_checkpoints a JOIN runtime_runs r ON r.id=a.run_id WHERE a.state IN ('pending','answered') AND r.state NOT IN ('completed','failed','aborted') UNION ALL SELECT t.checkpoint_json FROM turn_checkpoints t JOIN runtime_runs r ON r.id=t.run_id WHERE r.state NOT IN ('completed','failed','aborted') UNION ALL SELECT child.value FROM frames,json_each(frames.frame,'$.react.children') child WHERE child.type='object') SELECT 1 FROM frames WHERE json_extract(frame,'$.metadata.child_run_id')=runtime_runs.id) LIMIT 500",
        )
        .bind(booted_at)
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
              AND NOT EXISTS (SELECT 1 FROM approval_checkpoints a WHERE a.run_id=runtime_runs.id AND a.state IN ('pending','answered')) AND NOT EXISTS (SELECT 1 FROM approval_requests q WHERE q.run_id=runtime_runs.id AND q.state IN ('pending','answered')) AND NOT EXISTS (SELECT 1 FROM turn_checkpoints t WHERE t.run_id=runtime_runs.id) AND NOT EXISTS (WITH RECURSIVE frames(frame) AS (SELECT a.checkpoint_json FROM approval_checkpoints a JOIN runtime_runs r ON r.id=a.run_id WHERE a.state IN ('pending','answered') AND r.state NOT IN ('completed','failed','aborted') UNION ALL SELECT t.checkpoint_json FROM turn_checkpoints t JOIN runtime_runs r ON r.id=t.run_id WHERE r.state NOT IN ('completed','failed','aborted') UNION ALL SELECT child.value FROM frames,json_each(frames.frame,'$.react.children') child WHERE child.type='object') SELECT 1 FROM frames WHERE json_extract(frame,'$.metadata.child_run_id')=runtime_runs.id)
            "#,
        )
        .bind(&now)
        .bind(booted_at)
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

    /// Reset run history, retaining unresolved/invalid managed evidence.
    /// Retained workers are aborted, not revived;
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
            "SELECT id FROM runtime_runs WHERE conversation_id=?1 AND EXISTS ({evidence})"
        ))
        .bind(conversation_id)
        .bind(&invalid)
        .fetch_all(&mut *tx)
        .await?;
        let now = Utc::now().to_rfc3339();
        let retired: Vec<String> = sqlx::query_scalar(&format!(
            "UPDATE runtime_runs SET state='aborted',abort_requested=1,queue_position=NULL,active_tool=NULL,completed_at=?3,updated_at=?3 \
             WHERE conversation_id=?1 AND state NOT IN ('completed','failed','aborted') \
             AND EXISTS ({evidence}) RETURNING id"
        ))
        .bind(conversation_id).bind(&invalid).bind(now)
        .fetch_all(&mut *tx).await?;
        let mut cleared: Vec<String> = sqlx::query_scalar(&format!(
            "DELETE FROM runtime_runs WHERE conversation_id=?1 \
             AND NOT EXISTS ({evidence}) RETURNING id"
        ))
        .bind(conversation_id)
        .bind(&invalid)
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
