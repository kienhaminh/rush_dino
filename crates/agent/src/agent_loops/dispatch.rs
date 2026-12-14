use chrono::{DateTime, Utc};
use uuid::Uuid;

use rushdino_common::{AppError, Result};

use crate::{
    agent_manager::AgentManager,
    agent_message_store::{AgentMessage, AgentMessageState, AgentMessageStore, SendMessageOptions},
    background_model::BackgroundModels,
    safety::{AutoPause, ItemKind},
};

use super::{
    schedule::{format_utc, validate_schedule},
    AgentLoop, AgentLoopStore,
};

// The quiet setting may change between enqueue and admission. Use the same snapshot
// as completion, replacing the suffix attached by older dispatchers on pending runs.
pub(crate) fn routine_input(content: &str, has_destination: bool, quiet: bool) -> String {
    const LEGACY_QUIET: &str = "\n\nQuiet mode is enabled: if there is nothing actionable or new to report, reply with `[NO_UPDATE]`.";
    let task = content.strip_suffix(LEGACY_QUIET).unwrap_or(content);
    let delivery = if has_destination {
        include_str!("../../../catalog/prompts/chat/routine-origin.md")
    } else {
        include_str!("../../../catalog/prompts/chat/routine-private.md")
    };
    let mut input = format!("{task}\n\n{delivery}");
    if quiet {
        input.push_str(concat!(
            "\n",
            include_str!("../../../catalog/prompts/chat/routine-quiet.md")
        ));
    }
    input
}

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
             last_error, created_at, updated_at, origin_chat_id \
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
        if !agent_manager.is_main(&loop_item.agent_id)
            && auto_pause
                .is_paused(ItemKind::Agent, &loop_item.agent_id)
                .await?
        {
            sqlx::query("UPDATE agent_loops SET last_status='skipped_paused', last_error='agent is auto-paused', updated_at=?2 WHERE id=?1")
                .bind(&loop_item.id).bind(format_utc(now)).execute(self.pool.as_ref()).await?;
            return Err(crate::safety::agent_paused(&loop_item.agent_id));
        }

        let Some(template) = agent_manager.get_by_id(&loop_item.agent_id) else {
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
            .commit_loop_dispatch(&loop_item, message_store, background, now, false)
            .await?
            .ok_or_else(|| AppError::Conflict("routine no longer exists".into()))?;
        let updated = self
            .get(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("unknown agent loop: {id}")))?;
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
        if !agent_manager.is_main(&loop_item.agent_id)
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

        let Some(template) = agent_manager.get_by_id(&loop_item.agent_id) else {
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

        self.commit_loop_dispatch(loop_item, message_store, background, now, true)
            .await
    }

    async fn commit_loop_dispatch(
        &self,
        loop_item: &AgentLoop,
        message_store: &AgentMessageStore,
        background: Option<&BackgroundModels>,
        now: DateTime<Utc>,
        scheduled: bool,
    ) -> Result<Option<AgentMessage>> {
        let opts = self.loop_message_options(loop_item, background).await;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if scheduled {
            let current: Option<String> = sqlx::query_scalar(
                "SELECT next_run_at FROM agent_loops WHERE id = ?1 AND enabled = 1 AND updated_at = ?2 \
                 AND agent_id = ?3 AND name = ?4 AND prompt = ?5 AND interval_secs IS ?6 \
                 AND cron_expr IS ?7 AND model_tier IS ?8 AND timezone IS ?9 AND quiet_if_empty = ?10 \
                 AND origin_chat_id IS ?11",
            )
            .bind(&loop_item.id)
            .bind(&loop_item.updated_at)
            .bind(&loop_item.agent_id)
            .bind(&loop_item.name)
            .bind(&loop_item.prompt)
            .bind(loop_item.interval_secs)
            .bind(&loop_item.cron_expr)
            .bind(&loop_item.model_tier)
            .bind(&loop_item.timezone)
            .bind(loop_item.quiet_if_empty)
            .bind(&loop_item.origin_chat_id)
            .fetch_optional(&mut *tx)
            .await?
            .flatten();
            if current.as_deref() != loop_item.next_run_at.as_deref() || current.is_none() {
                return Ok(None);
            }
            let seen: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM agent_loop_occurrences WHERE loop_id=?1 AND due_at=?2)")
                .bind(&loop_item.id).bind(&current).fetch_one(&mut *tx).await?;
            if seen {
                return Ok(None);
            }
        } else {
            let exists: bool =
                sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM agent_loops WHERE id=?1)")
                    .bind(&loop_item.id)
                    .fetch_one(&mut *tx)
                    .await?;
            if !exists {
                return Ok(None);
            }
        }
        let msg = crate::agent_message_store::insert_structured(&mut tx, opts).await?;
        let now_str = format_utc(now);
        sqlx::query("INSERT INTO agent_loop_runs (id, loop_id, agent_id, message_id, status, summary, error, started_at, finished_at) VALUES (?1, ?2, ?3, ?4, 'dispatched', NULL, NULL, ?5, NULL)")
            .bind(Uuid::new_v4().to_string()).bind(&loop_item.id).bind(&loop_item.agent_id)
            .bind(&msg.id).bind(&now_str).execute(&mut *tx).await?;
        if scheduled {
            sqlx::query("INSERT INTO agent_loop_occurrences (loop_id, due_at, message_id) VALUES (?1, ?2, ?3)")
                .bind(&loop_item.id).bind(&loop_item.next_run_at).bind(&msg.id).execute(&mut *tx).await?;
        }
        let next = if loop_item.enabled {
            validate_schedule(loop_item.interval_secs, loop_item.cron_expr.as_deref())
                .ok()
                .map(|s| format_utc(s.next_after_in_tz(now, loop_item.timezone.as_deref())))
        } else {
            None
        };
        if scheduled {
            sqlx::query("UPDATE agent_loops SET next_run_at=?2, last_run_at=?3, last_message_id=?4, last_status='dispatched', last_error=NULL, updated_at=?3 WHERE id=?1")
                .bind(&loop_item.id).bind(next).bind(&now_str).bind(&msg.id).execute(&mut *tx).await?;
        } else {
            sqlx::query("UPDATE agent_loops SET last_run_at=?2, last_message_id=?3, last_status='dispatched', last_error=NULL, updated_at=?2 WHERE id=?1")
                .bind(&loop_item.id).bind(&now_str).bind(&msg.id).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        message_store.notify_pending();
        Ok(Some(msg))
    }

    async fn loop_message_options(
        &self,
        loop_item: &AgentLoop,
        background: Option<&BackgroundModels>,
    ) -> SendMessageOptions {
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
        let content = format!(
            "[Recurring loop: {}]\n\n{}",
            loop_item.name, loop_item.prompt
        );
        SendMessageOptions {
            from: "loop".to_owned(),
            to: loop_item.agent_id.clone(),
            content,
            state: AgentMessageState::Pending,
            kind: Some("request".to_owned()),
            assignment_tier,
            assignment_profile_id,
            assignment_model,
            loop_id: Some(loop_item.id.clone()),
            root_chat_conversation_id: loop_item.origin_chat_id.clone(),
            ..Default::default()
        }
    }
}
