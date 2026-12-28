use chrono::Utc;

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

        let policy = RunPolicySnapshot::default();
        loop {
            let mut tx = self.pool.begin().await?;
            let ids: Vec<String> = sqlx::query_scalar(
                "UPDATE runtime_runs SET state='failed', error=?3, reason=?3,
                 started_at=COALESCE(started_at,?1),completed_at=?1,updated_at=?1
                 WHERE id IN (SELECT id FROM runtime_runs
                 WHERE state NOT IN ('completed','failed','aborted') AND created_at < ?2
                 LIMIT 500) RETURNING id",
            )
            .bind(&now)
            .bind(booted_at)
            .bind(crate::runtime::RESTART_INTERRUPTED_REASON)
            .fetch_all(&mut *tx)
            .await?;
            for id in &ids {
                super::events::event_insert(
                    id,
                    "reconciled_after_restart",
                    Some(RunState::Failed),
                    None,
                    Some(
                        "Run was marked failed after server restart to clear stale state."
                            .to_owned(),
                    ),
                    &policy,
                )
                .execute(&mut *tx)
                .await?;
            }
            tx.commit().await?;
            if ids.len() < 500 {
                return Ok(());
            }
        }
    }

    /// Deletes run records belonging to `conversation_id` and returns their IDs so callers can drop
    /// any held queue jobs.
    pub async fn delete_by_conversation_id(&self, conversation_id: &str) -> Result<Vec<String>> {
        sqlx::query_scalar("DELETE FROM runtime_runs WHERE conversation_id = ?1 RETURNING id")
            .bind(conversation_id)
            .fetch_all(self.pool.as_ref())
            .await
            .map_err(Into::into)
    }
}
