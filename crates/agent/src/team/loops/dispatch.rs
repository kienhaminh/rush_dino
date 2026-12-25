use chrono::{DateTime, Utc};
use uuid::Uuid;

use rushdino_common::{chat_prompt, AppError, Result};

use crate::{
    agent_manager::AgentManager,
    agent_message_store::{AgentMessage, AgentMessageState, AgentMessageStore, SendMessageOptions},
    background_model::BackgroundModels,
    safety::{AutoPause, ItemKind},
};

use super::{
    goals::{consume_goal_budget_in, load_goals_map, GoalBudgetOutcome},
    schedule::{format_utc, stored_schedule},
    AgentLoop, AgentLoopStore, SCHEDULE_KIND_ONCE,
};

enum CommitDispatch {
    Dispatched(Box<AgentMessage>),
    GoalUnavailable,
    Skipped,
}

// The quiet setting may change between enqueue and admission. Use the same snapshot
// as completion, replacing the suffix attached by older dispatchers on pending runs.
pub(crate) fn routine_input(
    content: &str,
    has_destination: bool,
    quiet: bool,
    same_thread: bool,
) -> String {
    const LEGACY_QUIET: &str = "\n\nQuiet mode is enabled: if there is nothing actionable or new to report, reply with `[NO_UPDATE]`.";
    let task = content.strip_suffix(LEGACY_QUIET).unwrap_or(content);
    let delivery = if same_thread && has_destination {
        chat_prompt!(routines.same_thread)
    } else if has_destination {
        chat_prompt!(routines.origin)
    } else {
        chat_prompt!(routines.private)
    };
    let mut input = format!("{task}\n\n{delivery}");
    if quiet && !same_thread {
        input.push_str(concat!("\n", chat_prompt!(routines.quiet)));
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
            "SELECT id, agent_id, name, prompt, schedule_kind, run_at, delivery_mode, skill_name, \
             playbook_settings_json, parent_loop_id, rearm_count, max_rearms, \
             interval_secs, cron_expr, enabled, \
             model_tier, timezone, quiet_if_empty, next_run_at, last_run_at, last_message_id, last_status, \
             last_error, created_at, updated_at, origin_chat_id \
             FROM routines \
             WHERE enabled = 1 AND next_run_at IS NOT NULL AND next_run_at <= ?1 \
             ORDER BY next_run_at ASC",
        )
        .bind(&now_str)
        .fetch_all(self.pool.as_ref())
        .await?;

        let mut goals = load_goals_map(self.pool.as_ref()).await?;
        let mut dispatched = 0usize;
        for row in rows {
            let mut loop_item = Self::map_row(row)?;
            loop_item.goal = goals.remove(&loop_item.id);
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
                Ok(CommitDispatch::Dispatched(_)) => dispatched += 1,
                Ok(CommitDispatch::GoalUnavailable | CommitDispatch::Skipped) => {}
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
            sqlx::query("UPDATE routines SET last_status='skipped_paused', last_error='agent is auto-paused', updated_at=?2 WHERE id=?1")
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

        match self
            .commit_loop_dispatch(&loop_item, message_store, background, now, false)
            .await?
        {
            CommitDispatch::Dispatched(msg) => {
                let updated = self
                    .get(id)
                    .await?
                    .ok_or_else(|| AppError::NotFound(format!("unknown agent loop: {id}")))?;
                Ok((updated, *msg))
            }
            CommitDispatch::GoalUnavailable => Err(AppError::Conflict(
                "goal is no longer active or has expired".into(),
            )),
            CommitDispatch::Skipped => Err(AppError::Conflict("routine no longer exists".into())),
        }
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
    ) -> Result<CommitDispatch> {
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
            return Ok(CommitDispatch::Skipped);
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
                return Ok(CommitDispatch::Skipped);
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
            return Ok(CommitDispatch::Skipped);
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
            return Ok(CommitDispatch::Skipped);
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
    ) -> Result<CommitDispatch> {
        let opts = self.loop_message_options(loop_item, background).await;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if scheduled {
            let current: Option<String> = sqlx::query_scalar(
                "SELECT next_run_at FROM routines WHERE id = ?1 AND enabled = 1 AND updated_at = ?2 \
                 AND agent_id = ?3 AND name = ?4 AND prompt = ?5 AND interval_secs IS ?6 \
                 AND cron_expr IS ?7 AND model_tier IS ?8 AND timezone IS ?9 AND quiet_if_empty = ?10 \
                 AND origin_chat_id IS ?11 AND schedule_kind = ?12 AND run_at IS ?13 \
                 AND delivery_mode = ?14 AND skill_name IS ?15",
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
            .bind(&loop_item.schedule_kind)
            .bind(&loop_item.run_at)
            .bind(&loop_item.delivery_mode)
            .bind(&loop_item.skill_name)
            .fetch_optional(&mut *tx)
            .await?
            .flatten();
            if current.as_deref() != loop_item.next_run_at.as_deref() || current.is_none() {
                return Ok(CommitDispatch::Skipped);
            }
            let seen: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM routine_occurrences WHERE loop_id=?1 AND due_at=?2)",
            )
            .bind(&loop_item.id)
            .bind(&current)
            .fetch_one(&mut *tx)
            .await?;
            if seen {
                return Ok(CommitDispatch::Skipped);
            }
        } else {
            let exists: bool =
                sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM routines WHERE id=?1)")
                    .bind(&loop_item.id)
                    .fetch_one(&mut *tx)
                    .await?;
            if !exists {
                return Ok(CommitDispatch::Skipped);
            }
        }
        match consume_goal_budget_in(&mut tx, &loop_item.id, now).await? {
            GoalBudgetOutcome::Proceed => {}
            GoalBudgetOutcome::Inactive | GoalBudgetOutcome::Expired => {
                tx.commit().await?;
                return Ok(CommitDispatch::GoalUnavailable);
            }
        }
        let msg = crate::agent_message_store::insert_structured(&mut tx, opts).await?;
        let now_str = format_utc(now);
        sqlx::query("INSERT INTO routine_runs (id, loop_id, agent_id, message_id, status, summary, error, started_at, finished_at) VALUES (?1, ?2, ?3, ?4, 'dispatched', NULL, NULL, ?5, NULL)")
            .bind(Uuid::new_v4().to_string()).bind(&loop_item.id).bind(&loop_item.agent_id)
            .bind(&msg.id).bind(&now_str).execute(&mut *tx).await?;
        if scheduled {
            sqlx::query(
                "INSERT INTO routine_occurrences (loop_id, due_at, message_id) VALUES (?1, ?2, ?3)",
            )
            .bind(&loop_item.id)
            .bind(&loop_item.next_run_at)
            .bind(&msg.id)
            .execute(&mut *tx)
            .await?;
        }
        let is_once = loop_item.schedule_kind == SCHEDULE_KIND_ONCE;
        let next = if is_once || !loop_item.enabled {
            None
        } else {
            stored_schedule(loop_item.interval_secs, loop_item.cron_expr.as_deref())
                .ok()
                .map(|s| format_utc(s.next_after_in_tz(now, loop_item.timezone.as_deref())))
        };
        if scheduled {
            let next_enabled = i64::from(!is_once);
            sqlx::query("UPDATE routines SET enabled=?5, next_run_at=?2, last_run_at=?3, last_message_id=?4, last_status='dispatched', last_error=NULL, updated_at=?3 WHERE id=?1")
                .bind(&loop_item.id).bind(next).bind(&now_str).bind(&msg.id).bind(next_enabled).execute(&mut *tx).await?;
        } else {
            sqlx::query("UPDATE routines SET last_run_at=?2, last_message_id=?3, last_status='dispatched', last_error=NULL, updated_at=?2 WHERE id=?1")
                .bind(&loop_item.id).bind(&now_str).bind(&msg.id).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        message_store.notify_pending();
        Ok(CommitDispatch::Dispatched(Box::new(msg)))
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
        let header = if loop_item.goal.is_some() {
            "Goal check"
        } else if loop_item.schedule_kind == SCHEDULE_KIND_ONCE {
            "One-shot check-in"
        } else {
            "Recurring loop"
        };
        let body = if loop_item.prompt.trim().is_empty() && loop_item.skill_name.is_some() {
            "Execute the bound playbook skill using the provided settings."
        } else {
            loop_item.prompt.as_str()
        };
        let content = format!("[{header}: {}]\n\n{body}", loop_item.name);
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
