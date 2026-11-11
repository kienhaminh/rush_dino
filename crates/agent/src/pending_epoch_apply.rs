//! Materialises pending prompt Epochs for conversations during idle Dreaming maintenance
//! (ADR context: pending boundaries), deferring while a Task Plan is active.
use rushdino_common::{
    models::{ConversationKind, DESKTOP_CONVERSATION_ID},
    Result,
};

impl crate::engine::AgentEngine {
    /// Rebinds every local user conversation whose bound Epoch differs from the current
    /// snapshot. Skips conversations with an active Task Plan. Returns conversation ids
    /// that were refreshed.
    pub async fn apply_pending_conversation_epochs(&self) -> Result<Vec<String>> {
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM conversations WHERE owner_id='local' AND archived_at IS NULL",
        )
        .fetch_all(self.pool.as_ref())
        .await?;
        let mut refreshed = Vec::new();
        for id in ids {
            if Self::conversation_plan_blocks_epoch_switch(self.pool.as_ref(), &id).await? {
                continue;
            }
            match self.try_refresh_pending_conversation_prompt(&id).await {
                Ok(true) => refreshed.push(id),
                Ok(false) => {}
                Err(rushdino_common::AppError::Conflict(_)) => {}
                Err(error) => tracing::warn!(conversation_id = %id, %error, "pending epoch apply skipped"),
            }
        }
        Ok(refreshed)
    }

    /// Whether a Task Plan is still running for this conversation (ADR: defer Epoch switch).
    pub(crate) async fn conversation_plan_blocks_epoch_switch(
        pool: &sqlx::SqlitePool,
        conversation_id: &str,
    ) -> Result<bool> {
        Ok(sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM tasks WHERE origin_conversation_id=?1 AND state IN ('planning','running','cancelling')) \
             OR EXISTS(SELECT 1 FROM task_planner_calls c JOIN tasks t ON t.task_id=c.task_id AND t.owner_id=c.owner_id \
               WHERE t.origin_conversation_id=?1 AND c.state='planning')",
        )
        .bind(conversation_id)
        .fetch_one(pool)
        .await?)
    }

    pub(crate) async fn try_refresh_pending_conversation_prompt(
        &self,
        conversation_id: &str,
    ) -> Result<bool> {
        let conversation = self.conversation.get_conversation(conversation_id).await?;
        if conversation.kind != ConversationKind::User {
            return Ok(false);
        }
        self.runtime
            .with_idle_conversation_lane(conversation_id, async {
                let Some(binding) = self.epochs.conversation_binding(conversation_id).await? else {
                    return Ok(false);
                };
                let fresh = self
                    .conversation_snapshot(conversation_id, binding.variant)
                    .await;
                if binding.epoch.digest == fresh.digest() {
                    self.pending_epoch_cache
                        .store(conversation_id, &binding.epoch.id, false);
                    return Ok(false);
                }
                self.retire_bootstrap();
                let epoch = self
                    .epochs
                    .rebind_conversation(conversation_id, binding.variant, fresh)
                    .await?;
                self.pending_epoch_cache
                    .store(conversation_id, &epoch.id, false);
                if conversation_id == DESKTOP_CONVERSATION_ID {
                    tracing::info!(epoch_id = %epoch.id, "desktop prompt epoch applied from maintenance");
                }
                Ok(true)
            })
            .await
    }
}
