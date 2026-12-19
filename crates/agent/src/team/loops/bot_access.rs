//! A bot managing routines itself. Main, outside a channel turn, manages every bot's routines;
//! any other bot only its own. Background turns and turns from an outside channel only read.

use chrono::Utc;

use rushdino_common::{error::RefusalKind, AppError, Result};

use super::{AgentLoop, AgentLoopRun, AgentLoopStore, CreateAgentLoopInput, UpdateAgentLoopInput};
use crate::{
    agent_manager::AgentManager,
    caller::{Caller, Turn},
    team_ops::normalize_agent_name,
    tool_contract::ToolContext,
};

/// A routine a bot asks for; `agent_id` names the bot it runs for, the asking bot by default.
pub(crate) struct NewRoutine {
    pub agent_id: Option<String>,
    pub name: Option<String>,
    pub prompt: Option<String>,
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
    actor_id: String,
    is_main: bool,
    background: bool,
    in_channel: bool,
    origin_chat: Option<String>,
}

impl<'a> BotRoutines<'a> {
    pub(crate) fn for_turn(
        store: &'a AgentLoopStore,
        agent_manager: &'a AgentManager,
        ctx: &ToolContext,
    ) -> Self {
        let actor_id = normalize_agent_name(ctx.actor_or_main());
        let actor_id = if actor_id.is_empty() || ctx.is_main() {
            agent_manager.get_main().id
        } else {
            actor_id
        };
        let in_channel = crate::channel_turn::channel_of_context(ctx).is_some();
        let is_main = Caller::from_context(ctx)
            .as_ref()
            .is_some_and(Caller::is_main)
            && !in_channel;
        // Only the runtime's authenticated chat context may select where a routine reports.
        let origin_chat = ctx
            .root_chat
            .as_ref()
            .map(|root| root.conversation_id.clone())
            .or_else(|| ctx.operator_chat_id.clone())
            .or_else(|| is_main.then(|| ctx.conversation_id.clone()).flatten());
        Self {
            store,
            agent_manager,
            actor_id,
            is_main,
            background: ctx.turn == Turn::Background,
            in_channel,
            origin_chat,
        }
    }

    /// Main lists `agent_id`'s routines, or every bot's; another bot lists its own.
    pub(crate) async fn list(&self, agent_id: Option<&str>) -> Result<Vec<AgentLoop>> {
        let requested = agent_id.map(normalize_agent_name).filter(|s| !s.is_empty());
        let filter = if self.is_main {
            requested
                .map(|id| self.agent_manager.resolve(&id))
                .transpose()?
        } else {
            Some(self.actor_id.clone())
        };
        self.store.list(filter.as_deref()).await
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
        self.may_change()?;
        let requested = routine
            .agent_id
            .as_deref()
            .map(normalize_agent_name)
            .filter(|s| !s.is_empty())
            .map(|id| self.agent_manager.resolve(&id))
            .transpose()?;
        let agent_id = match requested {
            Some(id) if !self.is_main && id != self.actor_id => {
                return Err(forbidden(
                    "routine_not_yours",
                    "peer bots may only create routines for themselves",
                ));
            }
            Some(id) => id,
            None => self.actor_id.clone(),
        };
        if let Some(chat) = &self.origin_chat {
            if !self.store.origin_chat_available(chat).await? {
                return Err(forbidden(
                    "routine_origin_unavailable",
                    "the originating chat is unavailable",
                ));
            }
        }
        self.store
            .create_with_origin(
                self.agent_manager,
                CreateAgentLoopInput {
                    agent_id,
                    name: required(routine.name, "name")?,
                    prompt: required(routine.prompt, "prompt")?,
                    interval_secs: routine.interval_secs,
                    cron_expr: routine.cron_expr,
                    enabled: routine.enabled,
                    model_tier: routine.model_tier,
                    timezone: routine.timezone,
                    quiet_if_empty: routine.quiet_if_empty,
                },
                Utc::now(),
                self.origin_chat.as_deref(),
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

    fn may_change(&self) -> Result<()> {
        if self.background {
            return Err(forbidden(
                "background_turn_read_only",
                "routines cannot be modified in read-only background turns",
            ));
        }
        if self.in_channel {
            return Err(forbidden(
                "channel_turn_forbidden",
                "a turn from an outside channel cannot create, update, or delete routines",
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
        if !self.is_main && existing.agent_id != self.actor_id {
            return Err(forbidden(
                "routine_not_yours",
                "peer bots may only manage their own routines",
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
