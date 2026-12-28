//! Bots manage their own schedules. Background turns only read. Outside channel turns may only create a
//! bounded one-shot check-in bound to that channel and bot (`same_thread`, quiet by default).

use chrono::Utc;

use rushdino_common::{error::RefusalKind, AppError, Result};

use super::{
    AgentLoop, AgentLoopRun, AgentLoopStore, CreateAgentLoopInput, UpdateAgentLoopInput,
    DELIVERY_MODE_SAME_THREAD, SCHEDULE_KIND_ONCE,
};
use crate::{
    agent_manager::AgentManager, caller::TurnAuthority, skill_manager::SkillManager,
    team_ops::normalize_agent_name, tool_contract::ToolContext,
};

/// A routine or one-shot check-in a bot asks for; `agent_id` names the bot it runs for, the asking
/// bot by default.
pub(crate) struct NewRoutine {
    pub agent_id: Option<String>,
    pub name: Option<String>,
    pub prompt: Option<String>,
    pub schedule_kind: Option<String>,
    pub run_at: Option<String>,
    pub after_seconds: Option<i64>,
    pub delivery_mode: Option<String>,
    pub skill_name: Option<String>,
    pub playbook_settings: Option<serde_json::Value>,
    pub parent_loop_id: Option<String>,
    pub max_rearms: Option<i64>,
    pub interval_secs: Option<i64>,
    pub cron_expr: Option<String>,
    pub enabled: Option<bool>,
    pub model_tier: Option<String>,
    pub timezone: Option<String>,
    pub quiet_if_empty: Option<bool>,
}

/// The routines one turn's bot may see and change.
pub(crate) struct BotRoutines<'a> {
    store: &'a AgentLoopStore,
    agent_manager: &'a AgentManager,
    skills: Option<&'a SkillManager>,
    actor_id: String,

    background: bool,
    running_loop_id: Option<String>,
    channel_id: Option<String>,
    origin_chat: Option<String>,
}

impl<'a> BotRoutines<'a> {
    #[cfg(test)]
    pub(crate) fn for_turn(
        store: &'a AgentLoopStore,
        agent_manager: &'a AgentManager,
        ctx: &ToolContext,
    ) -> Self {
        Self::for_turn_with_skills(store, agent_manager, None, ctx)
    }

    pub(crate) fn for_turn_with_skills(
        store: &'a AgentLoopStore,
        agent_manager: &'a AgentManager,
        skills: Option<&'a SkillManager>,
        ctx: &ToolContext,
    ) -> Self {
        let actor_id = normalize_agent_name(ctx.actor());
        let channel_id = crate::channel_turn::channel_of_context(ctx);
        // Only the runtime's authenticated chat context may select where a routine reports.
        let origin_chat = if let Some(cid) = channel_id.as_deref() {
            Some(crate::channel_turn::channel_conversation_id(cid))
        } else {
            ctx.root_chat
                .as_ref()
                .map(|root| root.conversation_id.clone())
                .or_else(|| ctx.operator_chat_id.clone())
                .or_else(|| {
                    (ctx.turn == TurnAuthority::Operator)
                        .then(|| ctx.conversation_id.clone())
                        .flatten()
                })
        };
        Self {
            store,
            agent_manager,
            skills,
            actor_id,

            background: ctx.turn == TurnAuthority::Background,
            running_loop_id: ctx.loop_id.clone(),
            channel_id,
            origin_chat,
        }
    }

    /// A bot may only list its own routines.
    pub(crate) async fn list(&self, agent_id: Option<&str>) -> Result<Vec<AgentLoop>> {
        let requested = agent_id.map(normalize_agent_name).filter(|s| !s.is_empty());
        if self.actor_id.is_empty()
            || requested.as_deref().is_some_and(|id| {
                self.agent_manager.resolve(id).ok().as_deref() != Some(&self.actor_id)
            })
        {
            return Err(forbidden(
                "routine_not_yours",
                "Only your own routines are accessible",
            ));
        }
        let mut own = self.store.list(Some(&self.actor_id)).await?;
        own.retain(|r| self.origin_chat.is_some() && r.origin_chat_id == self.origin_chat);
        Ok(own)
    }

    pub(crate) async fn get(&self, id: Option<String>) -> Result<AgentLoop> {
        self.load(&required(id, "id")?).await
    }

    /// The routine's latest runs, 20 by default.
    pub(crate) async fn list_runs(
        &self,
        id: Option<String>,
        limit: Option<i64>,
    ) -> Result<Vec<AgentLoopRun>> {
        let id = required(id, "id")?;
        self.load(&id).await?;
        self.store.list_runs(&id, limit.unwrap_or(20)).await
    }

    pub(crate) async fn create(&self, routine: NewRoutine) -> Result<AgentLoop> {
        if self.actor_id.is_empty() || self.background || self.running_loop_id.is_some() {
            return Err(forbidden(
                "background_turn_read_only",
                "routines cannot be created in background or routine turns",
            ));
        }
        let in_channel = self.channel_id.is_some();
        let requested_kind = routine
            .schedule_kind
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if in_channel && requested_kind != Some(SCHEDULE_KIND_ONCE) {
            return Err(forbidden(
                "channel_turn_forbidden",
                "a turn from an outside channel may only schedule a bounded one-shot check-in (`schedule_kind: once`)",
            ));
        }
        let requested = routine
            .agent_id
            .as_deref()
            .map(normalize_agent_name)
            .filter(|s| !s.is_empty())
            .map(|id| self.agent_manager.resolve(&id))
            .transpose()?;
        let agent_id = match requested {
            Some(id) if id != self.actor_id => {
                return Err(forbidden(
                    "routine_not_yours",
                    "bots may only create routines or check-ins for themselves",
                ));
            }
            Some(id) => id,
            None => self.actor_id.clone(),
        };
        if let Some(skill_name) = routine
            .skill_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            self.validate_skill(skill_name)?;
        }
        if let Some(chat) = &self.origin_chat {
            if !self.store.origin_chat_available(chat).await? {
                return Err(forbidden(
                    "routine_origin_unavailable",
                    "the originating chat is unavailable",
                ));
            }
        }
        let input = CreateAgentLoopInput {
            agent_id,
            name: required(routine.name, "name")?,
            prompt: routine.prompt.unwrap_or_default().trim().to_owned(),
            schedule_kind: if in_channel {
                Some(SCHEDULE_KIND_ONCE.to_owned())
            } else {
                routine.schedule_kind
            },
            run_at: routine.run_at,
            after_seconds: routine.after_seconds,
            delivery_mode: if in_channel {
                Some(DELIVERY_MODE_SAME_THREAD.to_owned())
            } else {
                routine.delivery_mode
            },
            skill_name: routine.skill_name,
            playbook_settings: routine.playbook_settings,
            parent_loop_id: routine.parent_loop_id,
            max_rearms: if in_channel {
                Some(super::schedule::CHANNEL_MAX_REARMS)
            } else {
                routine.max_rearms
            },
            interval_secs: if in_channel {
                None
            } else {
                routine.interval_secs
            },
            cron_expr: if in_channel { None } else { routine.cron_expr },
            enabled: routine.enabled,
            model_tier: routine.model_tier,
            timezone: routine.timezone,
            quiet_if_empty: if in_channel {
                Some(true)
            } else {
                routine.quiet_if_empty
            },
        };
        self.store
            .create_with_bounds(
                self.agent_manager,
                input,
                Utc::now(),
                self.origin_chat.as_deref(),
                in_channel,
            )
            .await
    }

    pub(crate) async fn update(
        &self,
        id: Option<String>,
        change: UpdateAgentLoopInput,
    ) -> Result<AgentLoop> {
        self.may_change()?;
        let id = required(id, "id")?;
        self.load(&id).await?;
        if let Some(Some(skill_name)) = &change.skill_name {
            let trimmed = skill_name.trim();
            if !trimmed.is_empty() {
                self.validate_skill(trimmed)?;
            }
        }
        self.store.update(&id, change, Utc::now()).await
    }

    /// Deletes the routine and returns its id.
    pub(crate) async fn delete(&self, id: Option<String>) -> Result<String> {
        self.may_change()?;
        let id = required(id, "id")?;
        self.load(&id).await?;
        self.store.delete(&id).await?;
        Ok(id)
    }

    fn validate_skill(&self, skill_name: &str) -> Result<()> {
        rushdino_common::skill_format::validate_name(skill_name)?;
        if let Some(skills) = self.skills {
            skills.snapshot(skill_name).map_err(|err| {
                AppError::Validation(format!(
                    "playbook skill `{skill_name}` is unavailable or disabled: {err}"
                ))
            })?;
        }
        Ok(())
    }

    fn may_change(&self) -> Result<()> {
        if self.actor_id.is_empty() || self.background || self.running_loop_id.is_some() {
            return Err(forbidden(
                "background_turn_read_only",
                "routines cannot be modified in background or routine turns",
            ));
        }
        if self.channel_id.is_some() {
            return Err(forbidden(
                "channel_turn_forbidden",
                "a turn from an outside channel cannot update or delete routines",
            ));
        }
        Ok(())
    }

    async fn load(&self, id: &str) -> Result<AgentLoop> {
        let existing = self
            .store
            .get(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("unknown routine: {id}")))?;
        if self.origin_chat.is_none()
            || existing.origin_chat_id != self.origin_chat
            || existing.agent_id != self.actor_id
        {
            return Err(forbidden(
                "routine_not_yours",
                "Only routines for this bot and chat are accessible",
            ));
        }
        Ok(existing)
    }
}

fn required(value: Option<String>, key: &str) -> Result<String> {
    value
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::Validation(format!("{key} is required")))
}

fn forbidden(code: &'static str, message: impl Into<String>) -> AppError {
    AppError::Refused {
        kind: RefusalKind::Forbidden,
        code,
        message: message.into(),
    }
}
