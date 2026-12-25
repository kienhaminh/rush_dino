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
    team_hierarchy::{HierarchyStore, Org},
};

use super::{
    bot_access::{authorize_existing, current_request, require_other_peer, Change},
    create_agent_for_caller, ensure_main_operator_turn_to, is_peer_operator_turn,
    normalize_agent_name, update_agent_for_caller, BotCapabilityContext, PersistTeammateInput,
};

/// A bot as other bots see it: its definition and its place in the org.
#[derive(Debug, Clone, Serialize)]
pub struct BotSummary {
    pub reports_to: Option<String>,
    pub direct_reports: Vec<String>,
    pub id: String,
    pub slug: String,
    pub is_main: bool,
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
            reports_to: org.manager_of(&agent.id).map(str::to_owned),
            direct_reports: org.reports_of(&agent.id),
            id: agent.id,
            slug: agent.slug,
            is_main: agent.is_main,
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

pub struct BotAdmin {
    pool: Arc<SqlitePool>,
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
            hierarchy: HierarchyStore::new(pool.clone()),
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
        let org = self.hierarchy.org().await?;
        let paused = self.auto_paused_agents().await?;
        let items: Vec<serde_json::Value> = std::iter::once(self.manager.get_main())
            .chain(self.manager.list())
            .map(|agent| {
                let is_paused = paused.contains(&agent.id);
                let mut value = json!(BotSummary::of(agent, &org));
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
        let org = self.hierarchy.org().await?;
        let paused = self.auto_paused_agents().await?;
        let is_paused = paused.contains(&bot.id);
        let mut value = json!(BotSummary::of(bot, &org));
        value["auto_paused"] = json!(is_paused);
        Ok(value)
    }

    /// Current activity and pending inter-bot requests across the team.
    pub async fn team_status(&self) -> Result<serde_json::Value> {
        let tasks = crate::bot_tasks::BotTaskStore::new(self.pool.clone());
        let items = crate::team_board::team_now_lines(&tasks, &self.messages).await?;
        Ok(json!({ "items": items }))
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
        let org = self.hierarchy.org().await?;
        Ok(json!({
            "system_prompt": bot.system_prompt,
            "temperament": bot.temperament,
            "profile": BotSummary::of(bot, &org),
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

    // Reject invalid relationships before saving the profile or waking the bot.
    async fn check_placement(
        &self,
        ctx: &ToolExecutionContext,
        bot: &str,
        reports_to: Option<&str>,
    ) -> Result<()> {
        if let Some(manager) = reports_to {
            ensure_main_operator_turn_to(ctx, "change whom a bot reports to")?;
            let manager = normalize_agent_name(manager);
            let manager = if manager.is_empty() {
                self.manager.get_main().id
            } else {
                self.manager.resolve(&manager)?
            };
            let bot = self
                .manager
                .get(bot)
                .map_or_else(|| normalize_agent_name(bot), |b| b.id);
            self.hierarchy
                .org()
                .await?
                .check_reports_to(&bot, &manager)?;
        }
        Ok(())
    }

    /// Creates a bot, which greets the operator first, and optionally places it under
    /// `reports_to`.
    pub async fn create(
        &self,
        ctx: &ToolExecutionContext,
        input: PersistTeammateInput,
        reports_to: Option<&str>,
    ) -> Result<BotSummary> {
        self.check_placement(ctx, &input.name, reports_to).await?;
        let saved = create_agent_for_caller(ctx, &self.manager, self.caps(), input).await?;
        let summary = self.placed(saved.clone(), reports_to).await?;
        crate::bot_greeting::queue_or_warn(&self.messages, &saved).await;
        Ok(summary)
    }

    /// Updates a bot, keeping every field `input` leaves out, and optionally moves it under
    /// `reports_to`.
    pub async fn update(
        &self,
        ctx: &ToolExecutionContext,
        input: PersistTeammateInput,
        reports_to: Option<&str>,
    ) -> Result<BotSummary> {
        self.check_placement(ctx, &input.name, reports_to).await?;
        let saved = update_agent_for_caller(ctx, &self.manager, self.caps(), input).await?;
        if saved.is_main {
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
        let bot = self.manager.resolve(&bot)?;
        self.hierarchy.set_reports_to(&bot, reports_to).await?;
        let org = self.hierarchy.org().await?;
        let manager = org.manager_of(&bot).map(str::to_owned);
        Ok((bot, manager))
    }

    async fn placed(&self, saved: AgentTemplate, reports_to: Option<&str>) -> Result<BotSummary> {
        if let Some(manager) = reports_to {
            self.hierarchy
                .set_reports_to(&saved.id, Some(manager))
                .await?;
        }
        let org = self.hierarchy.org().await?;
        Ok(BotSummary::of(saved, &org))
    }
}
