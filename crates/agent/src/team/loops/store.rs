use chrono::{DateTime, Utc};
use sqlx::Row;
use uuid::Uuid;

use rushdino_common::{AppError, Result};

use crate::{
    agent_manager::AgentManager,
    team_ops::{normalize_agent_name, validate_model_tier},
};

use super::{
    goals::{
        insert_goal_in, load_goal, load_goals_map, transition_goal_terminal, update_goal_progress,
        validate_goal_input, AgentLoopGoal, DEFAULT_GOAL_INTERVAL_SECS, GOAL_STATUS_ABANDONED,
        GOAL_STATUS_ACTIVE, GOAL_STATUS_BLOCKED, GOAL_STATUS_COMPLETED,
    },
    schedule::{
        format_utc, normalize_timezone, stored_schedule, validate_once_run_at,
        validate_playbook_settings, validate_schedule, CHANNEL_MAX_ACTIVE_ONE_SHOTS,
        CHANNEL_MAX_REARMS, CHANNEL_ONCE_MAX_DELAY_SECS, CHANNEL_ONCE_MIN_DELAY_SECS,
        MAX_ACTIVE_ONE_SHOTS_PER_CHAT, MAX_ONCE_DELAY_SECS, MAX_REARMS_LIMIT, MIN_ONCE_DELAY_SECS,
    },
    AgentLoop, AgentLoopRun, AgentLoopStore, AgentLoopUsage, CreateAgentLoopInput,
    UpdateAgentLoopInput, DELIVERY_MODE_NEW_THREAD, DELIVERY_MODE_SAME_THREAD, SCHEDULE_KIND_ONCE,
    SCHEDULE_KIND_RECURRING,
};

const LOOP_COLUMNS: &str =
    "id, agent_id, name, prompt, schedule_kind, run_at, delivery_mode, skill_name, \
     playbook_settings_json, parent_loop_id, rearm_count, max_rearms, \
     interval_secs, cron_expr, enabled, model_tier, timezone, quiet_if_empty, \
     origin_chat_id, next_run_at, last_run_at, last_message_id, last_status, \
     last_error, created_at, updated_at";

fn normalize_schedule_kind(
    raw: Option<&str>,
    has_once_time: bool,
    has_recurring_time: bool,
) -> Result<&'static str> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        Some(SCHEDULE_KIND_RECURRING) => Ok(SCHEDULE_KIND_RECURRING),
        Some(SCHEDULE_KIND_ONCE) => Ok(SCHEDULE_KIND_ONCE),
        Some(other) => Err(AppError::Validation(format!(
            "invalid scheduleKind `{other}`: expected `recurring` or `once`"
        ))),
        None if has_once_time && !has_recurring_time => Ok(SCHEDULE_KIND_ONCE),
        None => Ok(SCHEDULE_KIND_RECURRING),
    }
}

fn normalize_delivery_mode(raw: Option<&str>, schedule_kind: &str) -> Result<&'static str> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        Some(DELIVERY_MODE_NEW_THREAD) => Ok(DELIVERY_MODE_NEW_THREAD),
        Some(DELIVERY_MODE_SAME_THREAD) => Ok(DELIVERY_MODE_SAME_THREAD),
        Some(other) => Err(AppError::Validation(format!(
            "invalid deliveryMode `{other}`: expected `new_thread` or `same_thread`"
        ))),
        None if schedule_kind == SCHEDULE_KIND_ONCE => Ok(DELIVERY_MODE_SAME_THREAD),
        None => Ok(DELIVERY_MODE_NEW_THREAD),
    }
}

fn normalize_skill_name(raw: Option<&str>) -> Result<Option<String>> {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    rushdino_common::skill_format::validate_name(trimmed)?;
    Ok(Some(trimmed.to_owned()))
}

impl AgentLoopStore {
    pub async fn list(&self, agent_id: Option<&str>) -> Result<Vec<AgentLoop>> {
        let rows = match agent_id.map(normalize_agent_name).filter(|s| !s.is_empty()) {
            Some(agent_id) => {
                sqlx::query(&format!(
                    "SELECT {LOOP_COLUMNS} FROM agent_loops WHERE agent_id = ?1 ORDER BY created_at DESC, name ASC"
                ))
                .bind(agent_id)
                .fetch_all(self.pool.as_ref())
                .await?
            }
            None => {
                sqlx::query(&format!(
                    "SELECT {LOOP_COLUMNS} FROM agent_loops ORDER BY created_at DESC, name ASC"
                ))
                .fetch_all(self.pool.as_ref())
                .await?
            }
        };
        let mut items: Vec<AgentLoop> = rows
            .into_iter()
            .map(Self::map_row)
            .collect::<Result<Vec<_>>>()?;
        let mut goals = load_goals_map(self.pool.as_ref()).await?;
        for item in &mut items {
            item.goal = goals.remove(&item.id);
        }
        Ok(items)
    }

    pub async fn get(&self, id: &str) -> Result<Option<AgentLoop>> {
        let row = sqlx::query(&format!(
            "SELECT {LOOP_COLUMNS} FROM agent_loops WHERE id = ?1"
        ))
        .bind(id)
        .fetch_optional(self.pool.as_ref())
        .await?;
        let Some(mut item) = row.map(Self::map_row).transpose()? else {
            return Ok(None);
        };
        item.goal = load_goal(self.pool.as_ref(), &item.id).await?;
        Ok(Some(item))
    }

    /// Whether `chat_id` is a live desktop chat, paired Telegram DM, or active channel a routine
    /// or check-in may report to.
    pub(crate) async fn origin_chat_available(&self, chat_id: &str) -> Result<bool> {
        if let Some(channel_id) = crate::channel_turn::channel_of_conversation(chat_id) {
            return Ok(sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM channels WHERE id = ?1 AND state = 'active')",
            )
            .bind(channel_id)
            .fetch_one(self.pool.as_ref())
            .await?);
        }
        Ok(sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM conversations WHERE id=? AND owner_id='local' \
             AND source IN ('desktop','session','desktop_peer','telegram_dm') AND archived_at IS NULL)",
        )
        .bind(chat_id)
        .fetch_one(self.pool.as_ref())
        .await?)
    }

    pub async fn create(
        &self,
        agent_manager: &AgentManager,
        input: CreateAgentLoopInput,
        now: DateTime<Utc>,
    ) -> Result<AgentLoop> {
        self.create_with_origin(agent_manager, input, now, None)
            .await
    }

    pub async fn create_with_origin(
        &self,
        agent_manager: &AgentManager,
        input: CreateAgentLoopInput,
        now: DateTime<Utc>,
        origin_chat_id: Option<&str>,
    ) -> Result<AgentLoop> {
        self.create_with_bounds(agent_manager, input, now, origin_chat_id, false)
            .await
    }

    pub(crate) async fn create_with_bounds(
        &self,
        agent_manager: &AgentManager,
        input: CreateAgentLoopInput,
        now: DateTime<Utc>,
        origin_chat_id: Option<&str>,
        channel_bounded: bool,
    ) -> Result<AgentLoop> {
        let agent_id = normalize_agent_name(&input.agent_id);
        if agent_id.is_empty() {
            return Err(AppError::Validation("agentId is required".to_owned()));
        }
        let agent_id = agent_manager
            .resolve(&agent_id)
            .map_err(|_| AppError::Validation(format!("unknown agent: {agent_id}")))?;

        let name = input.name.trim().to_owned();
        if name.is_empty() {
            return Err(AppError::Validation("loop name is required".to_owned()));
        }
        let validated_goal = input
            .goal
            .as_ref()
            .map(|g| validate_goal_input(g, now))
            .transpose()?;
        let skill_name = normalize_skill_name(input.skill_name.as_deref())?;
        let prompt = {
            let trimmed = input.prompt.trim().to_owned();
            if trimmed.is_empty() {
                if let Some(goal) = &validated_goal {
                    goal.desired_outcome.clone()
                } else {
                    trimmed
                }
            } else {
                trimmed
            }
        };
        if prompt.is_empty() && skill_name.is_none() {
            return Err(AppError::Validation(
                "loop prompt, skillName, or goal is required".to_owned(),
            ));
        }
        let playbook_settings_json = validate_playbook_settings(input.playbook_settings.as_ref())?;

        let cron_expr = input
            .cron_expr
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let has_once_time = input
            .run_at
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
            || input.after_seconds.is_some();
        let has_recurring_time = input.interval_secs.is_some() || cron_expr.is_some();
        let schedule_kind = normalize_schedule_kind(
            input.schedule_kind.as_deref(),
            has_once_time,
            has_recurring_time,
        )?;
        if validated_goal.is_some() && schedule_kind != SCHEDULE_KIND_RECURRING {
            return Err(AppError::Validation(
                "goals must use scheduleKind `recurring` with bounded maxChecks or expiresAt"
                    .to_owned(),
            ));
        }
        if channel_bounded && schedule_kind != SCHEDULE_KIND_ONCE {
            return Err(AppError::Validation(
                "outside channels may only schedule one-shot check-ins".to_owned(),
            ));
        }
        let delivery_mode = if channel_bounded {
            DELIVERY_MODE_SAME_THREAD
        } else {
            normalize_delivery_mode(input.delivery_mode.as_deref(), schedule_kind)?
        };
        let model_tier = input
            .model_tier
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(validate_model_tier)
            .transpose()?;
        let timezone = normalize_timezone(input.timezone.as_deref())?;
        let quiet_if_empty = if channel_bounded || validated_goal.is_some() {
            true
        } else {
            input
                .quiet_if_empty
                .unwrap_or(schedule_kind == SCHEDULE_KIND_ONCE)
        };
        let enabled = input.enabled.unwrap_or(true);
        let effective_interval_secs =
            if validated_goal.is_some() && input.interval_secs.is_none() && cron_expr.is_none() {
                Some(DEFAULT_GOAL_INTERVAL_SECS)
            } else {
                input.interval_secs
            };

        let (
            interval_secs,
            cron_expr,
            run_at,
            next_run_at,
            parent_loop_id,
            rearm_count,
            max_rearms,
        ) = if schedule_kind == SCHEDULE_KIND_ONCE {
            if has_recurring_time {
                return Err(AppError::Validation(
                    "one-shot check-ins cannot specify intervalSecs or cronExpr".to_owned(),
                ));
            }
            let (min_delay, max_delay, per_chat_cap, rearm_cap) = if channel_bounded {
                (
                    CHANNEL_ONCE_MIN_DELAY_SECS,
                    CHANNEL_ONCE_MAX_DELAY_SECS,
                    CHANNEL_MAX_ACTIVE_ONE_SHOTS,
                    CHANNEL_MAX_REARMS,
                )
            } else {
                (
                    MIN_ONCE_DELAY_SECS,
                    MAX_ONCE_DELAY_SECS,
                    MAX_ACTIVE_ONE_SHOTS_PER_CHAT,
                    MAX_REARMS_LIMIT,
                )
            };
            let due = validate_once_run_at(
                input.run_at.as_deref(),
                input.after_seconds,
                now,
                min_delay,
                max_delay,
            )?;
            let requested_max_rearms = input.max_rearms.unwrap_or(if channel_bounded {
                CHANNEL_MAX_REARMS
            } else {
                0
            });
            if !(0..=rearm_cap).contains(&requested_max_rearms) {
                return Err(AppError::Validation(format!(
                    "maxRearms must be between 0 and {rearm_cap}"
                )));
            }
            let parent_loop_id = input
                .parent_loop_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let (rearm_count, effective_max_rearms) = if let Some(parent_id) = &parent_loop_id {
                let parent = self.get(parent_id).await?.ok_or_else(|| {
                    AppError::NotFound(format!("unknown parent loop: {parent_id}"))
                })?;
                if parent.rearm_count >= parent.max_rearms {
                    return Err(AppError::Validation(format!(
                        "one-shot check-in reached its re-arm limit ({})",
                        parent.max_rearms
                    )));
                }
                (parent.rearm_count + 1, parent.max_rearms.min(rearm_cap))
            } else {
                (0, requested_max_rearms)
            };
            if enabled {
                self.ensure_room_for_one_shot(
                    origin_chat_id,
                    per_chat_cap,
                    channel_bounded.then_some(agent_id.as_str()),
                )
                .await?;
            }
            let due_str = format_utc(due);
            (
                None,
                None,
                Some(due_str.clone()),
                enabled.then_some(due_str),
                parent_loop_id,
                rearm_count,
                effective_max_rearms,
            )
        } else {
            if has_once_time {
                return Err(AppError::Validation(
                    "recurring routines cannot specify runAt or afterSeconds".to_owned(),
                ));
            }
            let schedule = validate_schedule(effective_interval_secs, cron_expr.as_deref())?;
            if enabled {
                self.ensure_room_for_enabled().await?;
            }
            let next_run_at =
                enabled.then(|| format_utc(schedule.next_after_in_tz(now, timezone.as_deref())));
            (
                effective_interval_secs,
                cron_expr,
                None,
                next_run_at,
                None,
                0,
                0,
            )
        };

        let now_str = format_utc(now);
        let id = Uuid::new_v4().to_string();

        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query(
            "INSERT INTO agent_loops \
             (id, agent_id, name, prompt, schedule_kind, run_at, delivery_mode, skill_name, \
              playbook_settings_json, parent_loop_id, rearm_count, max_rearms, \
              interval_secs, cron_expr, enabled, model_tier, \
              timezone, quiet_if_empty, next_run_at, last_run_at, last_message_id, last_status, last_error, created_at, updated_at, origin_chat_id) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, NULL, NULL, NULL, NULL, ?20, ?20, ?21)",
        )
        .bind(&id)
        .bind(&agent_id)
        .bind(&name)
        .bind(&prompt)
        .bind(schedule_kind)
        .bind(&run_at)
        .bind(delivery_mode)
        .bind(&skill_name)
        .bind(&playbook_settings_json)
        .bind(&parent_loop_id)
        .bind(rearm_count)
        .bind(max_rearms)
        .bind(interval_secs)
        .bind(&cron_expr)
        .bind(i64::from(enabled))
        .bind(&model_tier)
        .bind(&timezone)
        .bind(i64::from(quiet_if_empty))
        .bind(&next_run_at)
        .bind(&now_str)
        .bind(origin_chat_id)
        .execute(&mut *tx)
        .await?;
        if let Some(goal) = &validated_goal {
            insert_goal_in(&mut tx, &id, goal, &now_str).await?;
        }
        tx.commit().await?;

        self.get(&id)
            .await?
            .ok_or_else(|| AppError::Agent("failed to reload created agent loop".to_owned()))
    }

    pub async fn update(
        &self,
        id: &str,
        input: UpdateAgentLoopInput,
        now: DateTime<Utc>,
    ) -> Result<AgentLoop> {
        let current = self
            .get(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("unknown agent loop: {id}")))?;

        let name = match input.name {
            Some(raw) => {
                let trimmed = raw.trim().to_owned();
                if trimmed.is_empty() {
                    return Err(AppError::Validation("loop name is required".to_owned()));
                }
                trimmed
            }
            None => current.name,
        };
        let skill_name = match input.skill_name {
            Some(val) => normalize_skill_name(val.as_deref())?,
            None => current.skill_name,
        };
        let prompt = match input.prompt {
            Some(raw) => {
                let trimmed = raw.trim().to_owned();
                if trimmed.is_empty() && skill_name.is_none() {
                    return Err(AppError::Validation(
                        "loop prompt or skillName is required".to_owned(),
                    ));
                }
                trimmed
            }
            None => current.prompt,
        };
        let playbook_settings_json = match input.playbook_settings {
            Some(val) => validate_playbook_settings(val.as_ref())?,
            None => validate_playbook_settings(current.playbook_settings.as_ref())?,
        };
        let delivery_mode = match input.delivery_mode {
            Some(val) => normalize_delivery_mode(Some(&val), &current.schedule_kind)?.to_owned(),
            None => current.delivery_mode,
        };
        let max_rearms = match input.max_rearms {
            Some(val) if current.schedule_kind == SCHEDULE_KIND_ONCE => {
                if !(0..=MAX_REARMS_LIMIT).contains(&val) {
                    return Err(AppError::Validation(format!(
                        "maxRearms must be between 0 and {MAX_REARMS_LIMIT}"
                    )));
                }
                val
            }
            _ => current.max_rearms,
        };
        let model_tier = match input.model_tier {
            Some(val) => val
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(validate_model_tier)
                .transpose()?,
            None => current.model_tier,
        };
        let previous_timezone = current.timezone.clone();
        let timezone = match input.timezone {
            Some(val) => normalize_timezone(val.as_deref())?,
            None => current.timezone,
        };
        let quiet_if_empty = if current.goal.is_some() {
            if input.quiet_if_empty == Some(false) {
                return Err(AppError::Validation(
                    "goal loops must keep quietIfEmpty enabled".to_owned(),
                ));
            }
            true
        } else {
            input.quiet_if_empty.unwrap_or(current.quiet_if_empty)
        };
        let enabled = input.enabled.unwrap_or(current.enabled);
        if enabled && !current.enabled {
            if let Some(goal) = &current.goal {
                if goal.goal_status != GOAL_STATUS_ACTIVE {
                    return Err(AppError::Conflict(format!(
                        "cannot re-enable a {} goal",
                        goal.goal_status
                    )));
                }
            }
        }

        let (interval_secs, cron_expr, run_at, next_run_at) =
            if current.schedule_kind == SCHEDULE_KIND_ONCE {
                let run_at = match input.run_at {
                    Some(val) => {
                        let due = validate_once_run_at(
                            val.as_deref(),
                            None,
                            now,
                            MIN_ONCE_DELAY_SECS,
                            MAX_ONCE_DELAY_SECS,
                        )?;
                        Some(format_utc(due))
                    }
                    None => current.run_at.clone(),
                };
                if enabled && !current.enabled {
                    self.ensure_room_for_one_shot(
                        current.origin_chat_id.as_deref(),
                        MAX_ACTIVE_ONE_SHOTS_PER_CHAT,
                        None,
                    )
                    .await?;
                }
                let next_run_at = if enabled { run_at.clone() } else { None };
                (None, None, run_at, next_run_at)
            } else {
                let interval_secs = match input.interval_secs {
                    Some(val) => val,
                    None => current.interval_secs,
                };
                let previous_cron_expr = current.cron_expr.clone();
                let cron_expr = match input.cron_expr {
                    Some(val) => val
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned),
                    None => current.cron_expr,
                };
                // A schedule saved before the 15-minute floor may stay as it is (it runs at the floor);
                // a changed one must meet it.
                let schedule =
                    if interval_secs == current.interval_secs && cron_expr == previous_cron_expr {
                        stored_schedule(interval_secs, cron_expr.as_deref())?
                    } else {
                        validate_schedule(interval_secs, cron_expr.as_deref())?
                    };
                if enabled && !current.enabled {
                    self.ensure_room_for_enabled().await?;
                }
                let schedule_changed = interval_secs != current.interval_secs
                    || cron_expr != previous_cron_expr
                    || timezone != previous_timezone
                    || (enabled && !current.enabled);
                let next_run_at = if !enabled {
                    None
                } else if schedule_changed || current.next_run_at.is_none() {
                    Some(format_utc(
                        schedule.next_after_in_tz(now, timezone.as_deref()),
                    ))
                } else {
                    current.next_run_at
                };
                (interval_secs, cron_expr, None, next_run_at)
            };
        let now_str = format_utc(now);

        sqlx::query(
            "UPDATE agent_loops \
             SET name = ?2, prompt = ?3, run_at = ?4, delivery_mode = ?5, skill_name = ?6, \
                 playbook_settings_json = ?7, max_rearms = ?8, \
                 interval_secs = ?9, cron_expr = ?10, enabled = ?11, \
                 model_tier = ?12, timezone = ?13, quiet_if_empty = ?14, next_run_at = ?15, updated_at = ?16 \
             WHERE id = ?1",
        )
        .bind(id)
        .bind(&name)
        .bind(&prompt)
        .bind(&run_at)
        .bind(&delivery_mode)
        .bind(&skill_name)
        .bind(&playbook_settings_json)
        .bind(max_rearms)
        .bind(interval_secs)
        .bind(&cron_expr)
        .bind(i64::from(enabled))
        .bind(&model_tier)
        .bind(&timezone)
        .bind(i64::from(quiet_if_empty))
        .bind(&next_run_at)
        .bind(&now_str)
        .execute(self.pool.as_ref())
        .await?;

        self.get(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("unknown agent loop: {id}")))
    }

    /// Refuses to turn on one more recurring routine once the configured limit is reached.
    async fn ensure_room_for_enabled(&self) -> Result<()> {
        let max_routines = self.max_enabled_routines();
        let enabled: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM agent_loops WHERE enabled = 1 AND schedule_kind = 'recurring'",
        )
        .fetch_one(self.pool.as_ref())
        .await?;
        if enabled >= max_routines {
            return Err(AppError::Validation(format!(
                "{enabled} routines are already on, and at most {max_routines} can be; \
                 turn one off or delete one first"
            )));
        }
        Ok(())
    }

    async fn ensure_room_for_one_shot(
        &self,
        origin_chat_id: Option<&str>,
        per_chat_cap: i64,
        scoped_agent_id: Option<&str>,
    ) -> Result<()> {
        let max_one_shots = self.max_active_one_shots();
        let total: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM agent_loops WHERE enabled = 1 AND schedule_kind = 'once'",
        )
        .fetch_one(self.pool.as_ref())
        .await?;
        if total >= max_one_shots {
            return Err(AppError::Validation(format!(
                "{total} one-shot check-ins are already pending, and at most {max_one_shots} can be"
            )));
        }
        if let Some(chat_id) = origin_chat_id {
            let active_in_chat: i64 = match scoped_agent_id {
                Some(agent_id) => {
                    sqlx::query_scalar(
                        "SELECT COUNT(*) FROM agent_loops \
                         WHERE enabled = 1 AND schedule_kind = 'once' \
                           AND origin_chat_id = ?1 AND agent_id = ?2",
                    )
                    .bind(chat_id)
                    .bind(agent_id)
                    .fetch_one(self.pool.as_ref())
                    .await?
                }
                None => {
                    sqlx::query_scalar(
                        "SELECT COUNT(*) FROM agent_loops \
                         WHERE enabled = 1 AND schedule_kind = 'once' \
                           AND origin_chat_id = ?1",
                    )
                    .bind(chat_id)
                    .fetch_one(self.pool.as_ref())
                    .await?
                }
            };
            if active_in_chat >= per_chat_cap {
                return Err(AppError::Validation(format!(
                    "this chat already has {active_in_chat} pending check-in(s) (limit: {per_chat_cap})"
                )));
            }
        }
        Ok(())
    }

    pub async fn update_goal_progress(
        &self,
        loop_id: &str,
        current_state: Option<&str>,
        next_step: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<AgentLoopGoal> {
        update_goal_progress(self.pool.as_ref(), loop_id, current_state, next_step, now).await
    }

    pub async fn complete_goal(
        &self,
        loop_id: &str,
        summary: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<AgentLoopGoal> {
        transition_goal_terminal(
            self.pool.as_ref(),
            loop_id,
            GOAL_STATUS_COMPLETED,
            summary,
            now,
        )
        .await
    }

    pub async fn block_goal(
        &self,
        loop_id: &str,
        reason: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<AgentLoopGoal> {
        transition_goal_terminal(
            self.pool.as_ref(),
            loop_id,
            GOAL_STATUS_BLOCKED,
            reason,
            now,
        )
        .await
    }

    pub async fn abandon_goal(
        &self,
        loop_id: &str,
        reason: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<AgentLoopGoal> {
        transition_goal_terminal(
            self.pool.as_ref(),
            loop_id,
            GOAL_STATUS_ABANDONED,
            reason,
            now,
        )
        .await
    }

    pub async fn delete(&self, id: &str) -> Result<()> {
        let result = sqlx::query("DELETE FROM agent_loops WHERE id = ?1")
            .bind(id)
            .execute(self.pool.as_ref())
            .await?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound(format!("unknown agent loop: {id}")));
        }
        Ok(())
    }

    pub async fn finish_run_by_message(
        &self,
        loop_id: &str,
        message_id: &str,
        status: &str,
        summary: Option<&str>,
        error: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<()> {
        let mut conn = self.pool.acquire().await?;
        Self::finish_run_by_message_in(&mut conn, loop_id, message_id, status, summary, error, now)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn finish_run_by_message_in(
        conn: &mut sqlx::SqliteConnection,
        loop_id: &str,
        message_id: &str,
        status: &str,
        summary: Option<&str>,
        error: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<()> {
        let now_str = format_utc(now);
        sqlx::query(
            "UPDATE agent_loop_runs \
             SET status = ?2, summary = ?3, error = ?4, finished_at = ?5 \
             WHERE message_id = ?1",
        )
        .bind(message_id)
        .bind(status)
        .bind(summary)
        .bind(error)
        .bind(&now_str)
        .execute(&mut *conn)
        .await?;

        sqlx::query(
            "UPDATE agent_loops \
             SET last_status = ?2, last_error = ?3, updated_at = ?4 \
             WHERE id = ?1",
        )
        .bind(loop_id)
        .bind(status)
        .bind(error)
        .bind(&now_str)
        .execute(&mut *conn)
        .await?;
        Ok(())
    }

    pub async fn list_runs(&self, loop_id: &str, limit: i64) -> Result<Vec<AgentLoopRun>> {
        let clamped = limit.clamp(1, 100);
        // usage_metrics also contains fallback estimates. The trace's breakdownScaled flag is
        // set only for provider-reported usage; require every successful call to have that
        // provenance and reconcile its counts before presenting the aggregate as reported.
        let rows = sqlx::query(
            "WITH history AS ( \
                 SELECT id, loop_id, agent_id, message_id, status, summary, error, started_at, finished_at \
                 FROM agent_loop_runs WHERE loop_id = ?1 ORDER BY started_at DESC LIMIT ?2 \
             ) \
             SELECT h.*, r.id AS run_id, t.trace_id AS trace_id, \
                 u.prompt_tokens, u.completion_tokens, u.total_tokens \
             FROM history h \
             LEFT JOIN runtime_runs r ON r.id = ( \
                 SELECT rr.id FROM runtime_runs rr \
                 WHERE rr.conversation_id = 'routine:' || h.message_id AND rr.source = 'routine' \
                 ORDER BY rr.created_at DESC, rr.id DESC LIMIT 1 \
             ) \
             LEFT JOIN trace_spans t ON t.span_id = ( \
                 SELECT s.span_id FROM trace_spans s \
                 WHERE s.conversation_id = 'routine:' || h.message_id \
                   AND s.parent_span_id IS NULL AND s.kind = 'request' \
                 ORDER BY s.created_at DESC, s.span_id DESC LIMIT 1 \
             ) \
             LEFT JOIN usage_metrics u ON u.id = ( \
                 SELECT um.id FROM usage_metrics um \
                 WHERE um.conversation_id = 'routine:' || h.message_id \
                   AND (r.id IS NULL OR um.created_at >= r.created_at) \
                   AND EXISTS ( \
                       SELECT 1 FROM trace_spans calls \
                       WHERE calls.trace_id = t.trace_id AND calls.kind = 'llm_call' AND calls.status = 'ok' \
                       GROUP BY calls.trace_id \
                       HAVING COUNT(*) = SUM(CASE WHEN json_valid(calls.attributes_json) THEN \
                           CASE WHEN json_extract(calls.attributes_json, '$.breakdownScaled') = 1 \
                             AND calls.prompt_tokens IS NOT NULL AND calls.completion_tokens IS NOT NULL \
                             THEN 1 ELSE 0 END ELSE 0 END) \
                         AND SUM(calls.prompt_tokens) = um.prompt_tokens \
                         AND SUM(calls.completion_tokens) = um.completion_tokens \
                   ) \
                 ORDER BY um.created_at DESC, um.id DESC LIMIT 1 \
             ) \
             ORDER BY h.started_at DESC",
        )
        .bind(loop_id)
        .bind(clamped)
        .fetch_all(self.pool.as_ref())
        .await?;
        rows.into_iter()
            .map(|row| {
                Ok(AgentLoopRun {
                    id: row.try_get("id")?,
                    loop_id: row.try_get("loop_id")?,
                    agent_id: row.try_get("agent_id")?,
                    message_id: row.try_get("message_id")?,
                    run_id: row.try_get("run_id")?,
                    trace_id: row.try_get("trace_id")?,
                    usage: match row.try_get::<Option<i64>, _>("total_tokens")? {
                        Some(total_tokens) => Some(AgentLoopUsage {
                            prompt_tokens: row.try_get("prompt_tokens")?,
                            completion_tokens: row.try_get("completion_tokens")?,
                            total_tokens,
                        }),
                        None => None,
                    },
                    status: row.try_get("status")?,
                    summary: row.try_get("summary")?,
                    error: row.try_get("error")?,
                    started_at: row.try_get("started_at")?,
                    finished_at: row.try_get("finished_at")?,
                })
            })
            .collect()
    }

    pub(super) async fn record_outcome(
        &self,
        loop_item: &AgentLoop,
        message_id: Option<&str>,
        ran_at: Option<DateTime<Utc>>,
        status: &str,
        error: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<AgentLoop> {
        let is_once = loop_item.schedule_kind == SCHEDULE_KIND_ONCE;
        let next_run_at = if is_once || !loop_item.enabled {
            None
        } else {
            stored_schedule(loop_item.interval_secs, loop_item.cron_expr.as_deref())
                .ok()
                .map(|schedule| {
                    format_utc(schedule.next_after_in_tz(now, loop_item.timezone.as_deref()))
                })
        };
        let next_enabled = if is_once { false } else { loop_item.enabled };
        let last_run_at = ran_at
            .map(format_utc)
            .or_else(|| loop_item.last_run_at.clone());
        let last_message_id = message_id
            .map(str::to_owned)
            .or_else(|| loop_item.last_message_id.clone());
        let now_str = format_utc(now);

        sqlx::query(
            "UPDATE agent_loops \
             SET enabled = ?20, next_run_at = ?2, last_run_at = ?3, last_message_id = ?4, \
                 last_status = ?5, last_error = ?6, updated_at = ?7 \
             WHERE id = ?1 AND next_run_at IS ?8 AND enabled = ?9 AND updated_at = ?10 \
               AND agent_id = ?11 AND name = ?12 AND prompt = ?13 AND interval_secs IS ?14 \
               AND cron_expr IS ?15 AND model_tier IS ?16 AND timezone IS ?17 AND quiet_if_empty = ?18 \
               AND origin_chat_id IS ?19",
        )
        .bind(&loop_item.id)
        .bind(&next_run_at)
        .bind(&last_run_at)
        .bind(&last_message_id)
        .bind(status)
        .bind(error)
        .bind(&now_str)
        .bind(&loop_item.next_run_at)
        .bind(loop_item.enabled)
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
        .bind(i64::from(next_enabled))
        .execute(self.pool.as_ref())
        .await?;

        self.get(&loop_item.id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("unknown agent loop: {}", loop_item.id)))
    }
}
