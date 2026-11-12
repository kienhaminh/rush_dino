//! Automatic prompt refresh preserves active work and execution-owned Epochs.
use chrono::{DateTime, Utc};
use rushdino_common::{AppError, Result};

use crate::epoch::{EpochStore, PromptVariant};

impl crate::engine::AgentEngine {
    /// Refreshes idle user snapshots; Dreaming passes no inactivity cutoff.
    pub async fn apply_pending_conversation_epochs(
        &self,
        inactive_before: Option<DateTime<Utc>>,
    ) -> Result<Vec<String>> {
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM conversations WHERE owner_id='local' AND kind='user' \
             AND archived_at IS NULL AND source!='workflow_session'",
        )
        .fetch_all(self.pool.as_ref())
        .await?;
        let mut refreshed = Vec::new();
        for id in ids {
            match self
                .refresh_pending_conversation_epoch(&id, inactive_before)
                .await
            {
                Ok(true) => refreshed.push(id),
                Ok(false) => {}
                Err(AppError::Conflict(_)) => {}
                Err(error) => {
                    tracing::warn!(conversation_id = %id, %error, "pending epoch apply skipped")
                }
            }
        }
        Ok(refreshed)
    }

    async fn refresh_pending_conversation_epoch(
        &self,
        conversation_id: &str,
        inactive_before: Option<DateTime<Utc>>,
    ) -> Result<bool> {
        self.runtime
            .with_idle_conversation_lane(conversation_id, async {
                let Some(binding) = self.epochs.conversation_binding(conversation_id).await? else {
                    return Ok(false);
                };
                if binding.variant != PromptVariant::Operator {
                    return Ok(false);
                }
                let fresh = self
                    .conversation_snapshot(conversation_id, binding.variant)
                    .await?;
                self.invalidate_pending_epoch_cache();
                if binding.epoch.digest == fresh.digest() {
                    return Ok(false);
                }
                let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
                let eligible: bool = sqlx::query_scalar(
                    "WITH receipts AS ( \
                       SELECT u.* FROM telegram_updates u WHERE u.conversation_id=?1 OR EXISTS ( \
                         SELECT 1 FROM telegram_chat_bindings b WHERE b.conversation_id=?1 AND b.bot_id=u.bot_id AND b.chat_id=u.chat_id \
                       ) OR EXISTS ( \
                         SELECT 1 FROM telegram_group_bindings b WHERE b.conversation_id=?1 AND b.bot_id=u.bot_id AND b.chat_id=u.chat_id AND b.thread_id=COALESCE(u.message_thread_id,0) \
                       ) \
                     ) SELECT EXISTS(SELECT 1 FROM conversations WHERE id=?1 AND owner_id='local' AND kind='user' AND archived_at IS NULL AND source!='workflow_session') \
                     AND NOT EXISTS(SELECT 1 FROM tasks WHERE origin_conversation_id=?1 AND state NOT IN ('draft','completed','cancelled')) \
                     AND NOT EXISTS(SELECT 1 FROM task_planner_calls c JOIN tasks t ON t.task_id=c.task_id AND t.owner_id=c.owner_id WHERE t.origin_conversation_id=?1 AND c.state='planning') \
                     AND NOT EXISTS(SELECT 1 FROM runtime_runs WHERE (conversation_id=?1 OR session_id=?1 OR id IN (SELECT run_id FROM runtime_run_projects WHERE origin_conversation_id=?1)) AND state NOT IN ('completed','failed','aborted')) \
                     AND NOT EXISTS(SELECT 1 FROM agent_messages WHERE queue_key=?1 AND state IN ('pending','processing')) \
                     AND NOT EXISTS(SELECT 1 FROM receipts WHERE state IN ('received','observing','dispatching','running')) \
                     AND (?2 IS NULL OR NOT EXISTS( \
                       SELECT 1 FROM messages WHERE conversation_id=?1 AND julianday(created_at)>julianday(?2) \
                       UNION ALL SELECT 1 FROM runtime_runs WHERE (conversation_id=?1 OR session_id=?1 OR id IN (SELECT run_id FROM runtime_run_projects WHERE origin_conversation_id=?1)) AND julianday(updated_at)>julianday(?2) \
                       UNION ALL SELECT 1 FROM receipts WHERE julianday(updated_at)>julianday(?2)))",
                )
                .bind(conversation_id)
                .bind(inactive_before.map(|at| at.to_rfc3339()))
                .fetch_one(&mut *tx)
                .await?;
                if !eligible {
                    return Ok(false);
                }
                EpochStore::rebind_conversation_on(&mut tx, conversation_id, binding.variant, fresh)
                    .await?;
                tx.commit().await?;
                self.retire_bootstrap();
                Ok(true)
            })
            .await
    }
}
