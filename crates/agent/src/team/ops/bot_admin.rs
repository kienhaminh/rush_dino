//! Manage teammates in direct operator chats.

use std::sync::Arc;

use rushdino_common::{AppError, Result};
use rushdino_providers::Provider;
use serde::Serialize;
use serde_json::json;
use sqlx::SqlitePool;

use crate::{
    agent_manager::{AgentManager, AgentTemplate, BotAvatarSpec, PeerIdentity},
    agent_message_store::AgentMessageStore,
    runtime_context::ToolExecutionContext,
    safety::{AutoPause, ItemKind},
    skill_manager::SkillManager,
};

use super::{
    bot_access::{authorize_existing, current_request, require_other_peer, Change},
    create_agent_for_caller, ensure_main_operator_turn_to, is_peer_operator_turn,
    update_agent_for_caller, BotCapabilityContext, PersistTeammateInput,
};

/// A bot as other bots see it.
#[derive(Debug, Clone, Serialize)]
pub struct BotSummary {
    pub id: String,
    pub slug: String,
    pub is_main: bool,
    pub display_name: Option<String>,
    pub team_role: Option<String>,
    pub description: String,
    pub icon: Option<String>,
    pub color: Option<String>,
    pub avatar: Option<BotAvatarSpec>,
    pub skills: Option<String>,
    pub inbox_enabled: bool,
    pub model_tier: Option<String>,
    pub profile_id: Option<String>,
    pub model: Option<String>,
    pub effort: Option<rushdino_providers::types::ThinkingLevel>,
}

impl BotSummary {
    pub fn of(agent: AgentTemplate) -> Self {
        Self {
            id: agent.id,
            slug: agent.slug,
            is_main: agent.is_main,
            display_name: agent.display_name,
            team_role: agent.team_role,
            description: agent.description,
            icon: agent.icon,
            color: agent.color,
            avatar: agent.avatar,
            skills: agent.skills,
            inbox_enabled: agent.inbox_enabled,
            model_tier: agent.model_tier,
            profile_id: agent.profile_id,
            model: agent.model,
            effort: agent.effort,
        }
    }
}

pub struct BotAdmin {
    pool: Arc<SqlitePool>,
    manager: Arc<AgentManager>,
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
            pool,
            manager,
            messages,
            skills: None,
            provider: None,
        }
    }

    async fn auto_paused_agents(&self) -> Result<std::collections::HashSet<String>> {
        let rows: Vec<String> = sqlx::query_scalar(
            "SELECT item_id FROM auto_pause WHERE item_kind = 'agent' AND paused_reason IS NOT NULL",
        )
        .fetch_all(self.pool.as_ref())
        .await?;
        Ok(rows.into_iter().collect())
    }

    /// Public roster listing for any internal turn.
    pub async fn list_roster(&self) -> Result<serde_json::Value> {
        let paused = self.auto_paused_agents().await?;
        let items: Vec<serde_json::Value> = std::iter::once(self.manager.get_main())
            .chain(self.manager.list())
            .map(|agent| {
                let is_paused = paused.contains(&agent.id);
                let mut value = json!(BotSummary::of(agent));
                value["auto_paused"] = json!(is_paused);
                value
            })
            .collect();
        Ok(json!({ "items": items }))
    }

    /// Public roster profile for a single bot on non-operator internal turns.
    pub async fn get_roster(&self, raw_id: &str) -> Result<serde_json::Value> {
        let id = super::normalize_agent_name(raw_id);
        let bot = self
            .manager
            .get(&id)
            .ok_or_else(|| AppError::NotFound(format!("unknown agent: {id}")))?;
        let paused = self.auto_paused_agents().await?;
        let is_paused = paused.contains(&bot.id);
        let mut value = json!(BotSummary::of(bot));
        value["auto_paused"] = json!(is_paused);
        Ok(value)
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

    /// Read the editable profile without including personal memory.
    pub async fn get(&self, ctx: &ToolExecutionContext, id: &str) -> Result<serde_json::Value> {
        if is_peer_operator_turn(ctx) {
            require_other_peer(ctx, id)?;
            if let Some(target) = self.manager.get(id) {
                require_other_peer(ctx, &target.id)?;
                if target.is_main {
                    require_other_peer(ctx, "main")?;
                }
            }
            current_request(ctx)?;
        } else {
            ensure_main_operator_turn_to(ctx, "inspect bot settings")?;
        }
        let bot = self
            .manager
            .get(id)
            .ok_or_else(|| AppError::NotFound(format!("unknown agent: {id}")))?;
        let mut warnings = Vec::new();
        if let Some(skills) = self.skills.as_deref() {
            if let Err(error) = super::validate_capabilities(skills, bot.skills.as_deref()) {
                warnings.push(error.to_string());
            }
        }
        Ok(json!({
            "warnings": warnings,
            "revision": AgentManager::template_revision(&bot)?,
            "system_prompt": bot.system_prompt,
            "temperament": bot.temperament,
            "profile": BotSummary::of(bot),
        }))
    }

    pub async fn delete(&self, ctx: &ToolExecutionContext, ids: &[String]) -> Result<()> {
        let peers = authorize_existing(ctx, &self.manager, Change::Delete(ids)).await?;
        self.manager.delete_with_roster(ids, Some(&peers)).await
    }

    pub async fn resume(&self, ctx: &ToolExecutionContext, id: &str) -> Result<()> {
        let peers = authorize_existing(ctx, &self.manager, Change::Resume(id)).await?;
        let pool = self
            .manager
            .pool
            .as_deref()
            .ok_or_else(|| AppError::Agent("Bot health store unavailable".into()))?;
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        PeerIdentity::verify(&mut tx, &peers).await?;
        AutoPause::clear(&mut *tx, ItemKind::Agent, id).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Creates a bot, which greets the operator first.
    pub async fn create(
        &self,
        ctx: &ToolExecutionContext,
        input: PersistTeammateInput,
    ) -> Result<BotSummary> {
        let saved = create_agent_for_caller(ctx, &self.manager, self.caps(), input).await?;
        crate::bot_greeting::queue_or_warn(&self.messages, &saved).await;
        Ok(BotSummary::of(saved))
    }

    /// Updates a bot, keeping every field `input` leaves out.
    pub async fn update(
        &self,
        ctx: &ToolExecutionContext,
        input: PersistTeammateInput,
    ) -> Result<BotSummary> {
        let saved = update_agent_for_caller(ctx, &self.manager, self.caps(), input).await?;
        if saved.is_main {
            if let Some(pool) = ctx.run_pool.as_deref() {
                if let Err(error) = crate::fresh_bootstrap::mark_completed(pool).await {
                    tracing::warn!(%error, "could not retire fresh-install bootstrap after manage_bots update");
                }
            }
        }
        Ok(BotSummary::of(saved))
    }
}
