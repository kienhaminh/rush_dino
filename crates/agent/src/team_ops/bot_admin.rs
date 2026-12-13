//! Main's bot administration from a chat: create and update bot definitions and set whom a bot
//! reports to. Only Main in one of the operator's own chats may do these
//! ([`ensure_main_operator_turn_to`]).

use std::sync::Arc;

use rushdino_common::{AppError, Result};
use rushdino_providers::Provider;
use serde::Serialize;
use sqlx::SqlitePool;

use crate::{
    agent_manager::{AgentManager, AgentTemplate, BotAvatarSpec},
    agent_message_store::AgentMessageStore,
    runtime_context::ToolExecutionContext,
    skill_manager::SkillManager,
    team_hierarchy::{HierarchyStore, Org},
};

use super::{
    create_agent_for_caller, ensure_main_operator_turn_to, normalize_agent_name,
    update_agent_for_caller, BotCapabilityContext, PersistTeammateInput,
};

/// A bot as other bots see it: its definition and its place in the org.
#[derive(Debug, Clone, Serialize)]
pub struct BotSummary {
    pub reports_to: Option<String>,
    pub direct_reports: Vec<String>,
    pub id: String,
    pub display_name: Option<String>,
    pub description: String,
    pub rules: Option<String>,
    pub icon: Option<String>,
    pub color: Option<String>,
    pub avatar: Option<BotAvatarSpec>,
    pub claim_tags: Option<String>,
    pub skills: Option<String>,
    pub inbox_enabled: bool,
    pub model_tier: Option<String>,
    pub profile_id: Option<String>,
    pub model: Option<String>,
    pub effort: Option<rushdino_providers::types::ThinkingLevel>,
}

impl BotSummary {
    pub fn of(agent: AgentTemplate, org: &Org) -> Self {
        Self {
            reports_to: org.manager_of(&agent.name).map(str::to_owned),
            direct_reports: org.reports_of(&agent.name),
            id: agent.name,
            display_name: agent.display_name,
            description: agent.description,
            rules: agent.rules,
            icon: agent.icon,
            color: agent.color,
            avatar: agent.avatar,
            claim_tags: agent.claim_tags,
            skills: agent.skills,
            inbox_enabled: agent.inbox_enabled,
            model_tier: agent.model_tier,
            profile_id: agent.profile_id,
            model: agent.model,
            effort: agent.effort,
        }
    }
}

/// True when the turn is Main's own, in one of the operator's chats: the only turn that may
/// administer bots.
pub fn is_main_operator_turn(ctx: &ToolExecutionContext) -> bool {
    ensure_main_operator_turn_to(ctx, "administer bots").is_ok()
}

/// Bot definitions and reporting lines, changed by Main from an operator chat.
pub struct BotAdmin {
    manager: Arc<AgentManager>,
    hierarchy: HierarchyStore,
    messages: Arc<AgentMessageStore>,
    skills: Option<Arc<SkillManager>>,
    provider: Option<Arc<Provider>>,
}

impl BotAdmin {
    pub fn new(
        pool: Arc<SqlitePool>,
        messages: Arc<AgentMessageStore>,
        manager: Arc<AgentManager>,
    ) -> Self {
        Self {
            manager,
            hierarchy: HierarchyStore::new(pool),
            messages,
            skills: None,
            provider: None,
        }
    }

    /// Checks requested skills against `skills` and gives a new bot a default model from
    /// `provider` when no model or tier is chosen.
    pub fn with_capabilities(
        mut self,
        skills: Arc<SkillManager>,
        provider: Option<Arc<Provider>>,
    ) -> Self {
        self.skills = Some(skills);
        self.provider = provider;
        self
    }

    fn caps(&self) -> BotCapabilityContext<'_> {
        BotCapabilityContext {
            skill_manager: self.skills.as_deref(),
            provider: self.provider.as_deref(),
        }
    }

    /// Creates a bot, which greets the operator first, and optionally places it under
    /// `reports_to`.
    pub async fn create(
        &self,
        ctx: &ToolExecutionContext,
        input: PersistTeammateInput,
        reports_to: Option<&str>,
    ) -> Result<BotSummary> {
        let saved = create_agent_for_caller(ctx, &self.manager, self.caps(), input).await?;
        crate::bot_greeting::queue_or_warn(&self.messages, &saved).await;
        self.placed(saved, reports_to).await
    }

    /// Updates a bot, keeping every field `input` leaves out, and optionally moves it under
    /// `reports_to`.
    pub async fn update(
        &self,
        ctx: &ToolExecutionContext,
        input: PersistTeammateInput,
        reports_to: Option<&str>,
    ) -> Result<BotSummary> {
        let saved = update_agent_for_caller(ctx, &self.manager, self.caps(), input).await?;
        if saved.name == crate::agent_manager::MAIN_BOT_ID {
            if let Some(pool) = ctx.run_pool.as_deref() {
                if let Err(error) = crate::fresh_bootstrap::mark_completed(pool).await {
                    tracing::warn!(%error, "could not retire fresh-install bootstrap after manage_bots update");
                }
            }
        }
        self.placed(saved, reports_to).await
    }

    /// Sets whom `bot` reports to; `None` or `main` puts it directly under Main. Returns the bot
    /// and its manager now.
    pub async fn set_reports_to(
        &self,
        ctx: &ToolExecutionContext,
        bot: &str,
        reports_to: Option<&str>,
    ) -> Result<(String, Option<String>)> {
        ensure_main_operator_turn_to(ctx, "change whom a bot reports to")?;
        let bot = normalize_agent_name(bot);
        if bot.is_empty() {
            return Err(AppError::Validation("agent_id is required".to_owned()));
        }
        if self.manager.get(&bot).is_none() {
            return Err(AppError::NotFound(format!("unknown agent: {bot}")));
        }
        self.hierarchy.set_reports_to(&bot, reports_to).await?;
        let org = self.hierarchy.org().await?;
        let manager = org.manager_of(&bot).map(str::to_owned);
        Ok((bot, manager))
    }

    async fn placed(&self, saved: AgentTemplate, reports_to: Option<&str>) -> Result<BotSummary> {
        if let Some(manager) = reports_to {
            self.hierarchy
                .set_reports_to(&saved.name, Some(manager))
                .await?;
        }
        let org = self.hierarchy.org().await?;
        Ok(BotSummary::of(saved, &org))
    }
}
