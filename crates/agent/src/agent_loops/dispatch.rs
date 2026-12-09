use chrono::{DateTime, Utc};

use rushdino_common::{AppError, Result};

use crate::{
    agent_manager::AgentManager,
    agent_message_store::{AgentMessage, AgentMessageState, AgentMessageStore, SendMessageOptions},
    background_model::BackgroundModels,
    safety::{AutoPause, ItemKind},
};

use super::{schedule::format_utc, AgentLoop, AgentLoopStore};

impl AgentLoopStore {
    /// Dispatches all due enabled loops into `AgentMessageStore`, respecting `auto_pause`
    /// and spend budgets.
    pub async fn dispatch_due(
        &self,
        agent_manager: &AgentManager,
        message_store: &AgentMessageStore,
        auto_pause: &AutoPause,
        background: Option<&BackgroundModels>,
        now: DateTime<Utc>,
    ) -> Result<usize> {
        self.dispatch_due_inner(
            agent_manager,
            message_store,
            auto_pause,
            None,
            background,
            now,
        )
        .await
    }

    pub async fn dispatch_due_with_safety(
        &self,
        agent_manager: &AgentManager,
        message_store: &AgentMessageStore,
        safety: &crate::safety::Safety,
        background: Option<&BackgroundModels>,
        now: DateTime<Utc>,
    ) -> Result<usize> {
        self.dispatch_due_inner(
            agent_manager,
            message_store,
            safety.auto_pause.as_ref(),
            Some(safety),
            background,
            now,
        )
        .await
    }

    async fn dispatch_due_inner(
        &self,
        agent_manager: &AgentManager,
        message_store: &AgentMessageStore,
        auto_pause: &AutoPause,
        safety: Option<&crate::safety::Safety>,
        background: Option<&BackgroundModels>,
        now: DateTime<Utc>,
    ) -> Result<usize> {
        let now_str = format_utc(now);
        let rows = sqlx::query(
            "SELECT id, agent_id, name, prompt, interval_secs, cron_expr, enabled, \
             model_tier, timezone, quiet_if_empty, next_run_at, last_run_at, last_message_id, last_status, \
             last_error, created_at, updated_at \
             FROM agent_loops \
             WHERE enabled = 1 AND next_run_at IS NOT NULL AND next_run_at <= ?1 \
             ORDER BY next_run_at ASC",
        )
        .bind(&now_str)
        .fetch_all(self.pool.as_ref())
        .await?;

        let mut dispatched = 0usize;
        for row in rows {
            let loop_item = Self::map_row(row)?;
            match self
                .execute_dispatch(
                    &loop_item,
                    agent_manager,
                    message_store,
                    auto_pause,
                    safety,
                    background,
                    now,
                )
                .await
            {
                Ok(Some(_)) => dispatched += 1,
                Ok(None) => {}
                Err(err) => {
                    tracing::warn!(loop_id = %loop_item.id, agent_id = %loop_item.agent_id, error = %err, "agent loop dispatch failed");
                }
            }
        }
        Ok(dispatched)
    }

    /// Manually triggers one loop immediately, respecting `auto_pause`.
    pub async fn run_now(
        &self,
        id: &str,
        agent_manager: &AgentManager,
        message_store: &AgentMessageStore,
        auto_pause: &AutoPause,
        background: Option<&BackgroundModels>,
        now: DateTime<Utc>,
    ) -> Result<(AgentLoop, AgentMessage)> {
        let loop_item = self
            .get(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("unknown agent loop: {id}")))?;
        if loop_item.agent_id != crate::agent_manager::MAIN_BOT_ID
            && auto_pause
                .is_paused(ItemKind::Agent, &loop_item.agent_id)
                .await?
        {
            self.record_outcome(
                &loop_item,
                None,
                None,
                "skipped_paused",
                Some("agent is auto-paused"),
                now,
            )
            .await?;
            return Err(crate::safety::agent_paused(&loop_item.agent_id));
        }

        let Some(template) = agent_manager.get(&loop_item.agent_id) else {
            return Err(AppError::Validation(format!(
                "unknown agent: {}",
                loop_item.agent_id
            )));
        };
        if !template.inbox_enabled {
            return Err(AppError::Validation(format!(
                "agent {} has inbox disabled",
                loop_item.agent_id
            )));
        }

        let msg = self
            .send_loop_message(&loop_item, message_store, background)
            .await?;
        self.record_run_start(&loop_item, &msg.id, now).await?;
        let updated = self
            .record_outcome(
                &loop_item,
                Some(&msg.id),
                Some(now),
                "dispatched",
                None,
                now,
            )
            .await?;
        Ok((updated, msg))
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_dispatch(
        &self,
        loop_item: &AgentLoop,
        agent_manager: &AgentManager,
        message_store: &AgentMessageStore,
        auto_pause: &AutoPause,
        safety: Option<&crate::safety::Safety>,
        background: Option<&BackgroundModels>,
        now: DateTime<Utc>,
    ) -> Result<Option<AgentMessage>> {
        if loop_item.agent_id != crate::agent_manager::MAIN_BOT_ID
            && auto_pause
                .is_paused(ItemKind::Agent, &loop_item.agent_id)
                .await?
        {
            self.record_outcome(
                loop_item,
                None,
                None,
                "skipped_paused",
                Some("agent is auto-paused"),
                now,
            )
            .await?;
            return Ok(None);
        }

        if let Some(safety) = safety {
            if let Err(err) = safety.check_spend_budget().await {
                self.record_outcome(
                    loop_item,
                    None,
                    None,
                    "skipped_budget",
                    Some(&err.to_string()),
                    now,
                )
                .await?;
                return Ok(None);
            }
        }

        let Some(template) = agent_manager.get(&loop_item.agent_id) else {
            self.record_outcome(
                loop_item,
                None,
                None,
                "failed",
                Some(&format!("unknown agent: {}", loop_item.agent_id)),
                now,
            )
            .await?;
            return Ok(None);
        };
        if !template.inbox_enabled {
            self.record_outcome(
                loop_item,
                None,
                None,
                "skipped_disabled",
                Some("agent inbox is disabled"),
                now,
            )
            .await?;
            return Ok(None);
        }

        match self
            .send_loop_message(loop_item, message_store, background)
            .await
        {
            Ok(msg) => {
                self.record_run_start(loop_item, &msg.id, now).await?;
                self.record_outcome(loop_item, Some(&msg.id), Some(now), "dispatched", None, now)
                    .await?;
                Ok(Some(msg))
            }
            Err(err) => {
                let err_str = err.to_string();
                let _ = self
                    .record_outcome(loop_item, None, None, "failed", Some(&err_str), now)
                    .await;
                Err(err)
            }
        }
    }

    async fn send_loop_message(
        &self,
        loop_item: &AgentLoop,
        message_store: &AgentMessageStore,
        background: Option<&BackgroundModels>,
    ) -> Result<AgentMessage> {
        let (assignment_tier, assignment_profile_id, assignment_model) =
            match (loop_item.model_tier.as_deref(), background) {
                (Some(tier), Some(bg)) => match bg.selected_profile().await {
                    Ok(selected) => (
                        Some(tier.to_owned()),
                        Some(selected.profile_id),
                        Some(selected.provider.model().to_owned()),
                    ),
                    Err(_) => (None, None, None),
                },
                _ => (None, None, None),
            };
        let quiet_hint = if loop_item.quiet_if_empty {
            "\n\nQuiet mode is enabled: if there is nothing actionable or new to report, reply with `[NO_UPDATE]`."
        } else {
            ""
        };
        let content = format!(
            "[Recurring loop: {}]\n\n{}{}",
            loop_item.name, loop_item.prompt, quiet_hint
        );
        message_store
            .send_structured(SendMessageOptions {
                from: "loop".to_owned(),
                to: loop_item.agent_id.clone(),
                content,
                state: AgentMessageState::Pending,
                kind: Some("request".to_owned()),
                assignment_tier,
                assignment_profile_id,
                assignment_model,
                loop_id: Some(loop_item.id.clone()),
                ..Default::default()
            })
            .await
    }
}
