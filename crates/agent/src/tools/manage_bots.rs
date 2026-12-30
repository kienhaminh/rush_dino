use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::SqlitePool;
use std::sync::Arc;

use rushdino_common::{bot_identity::NAME_OR_TITLE_PATTERN, AppError, Result};

use super::{
    arg_types::{deserialize_names, EffortArg, ModelTierArg},
    require_non_empty,
};
use crate::{
    agent_manager::BotAvatarSpec,
    agent_message_store::origin_of_conversation,
    caller::TurnAuthority,
    groups::wakes::group_of_conversation,
    tasks::{access::denied, TaskStore},
    team_ops::{is_operator_turn, search_teammates, BotAdmin, PersistTeammateInput},
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
};

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ManageBotsAction {
    Search,
    #[serde(alias = "list_agents")]
    List,
    #[serde(alias = "get_agent")]
    Get,
    Create,
    Propose,
    Proposals,
    Approve,
    Reject,
    Update,
    Resume,
    Delete,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ManageBotsArgs {
    pub action: ManageBotsAction,
    pub query: Option<String>,
    pub offset: Option<usize>,
    pub proposal_id: Option<String>,
    #[schemars(length(min = 1))]
    pub slug: Option<String>,
    #[serde(alias = "agent_id")]
    #[schemars(length(min = 1))]
    pub bot_id: Option<String>,
    #[serde(alias = "agent_ids")]
    #[schemars(length(min = 1))]
    pub bot_ids: Option<Vec<String>>,
    #[schemars(length(min = 1))]
    pub expected_revision: Option<String>,
    #[schemars(length(min = 1, max = 40), regex(pattern = NAME_OR_TITLE_PATTERN))]
    pub display_name: Option<String>,
    #[serde(alias = "position")]
    #[schemars(length(max = 40), regex(pattern = NAME_OR_TITLE_PATTERN))]
    pub team_role: Option<String>,
    #[schemars(length(max = 160))]
    pub description: Option<String>,
    pub system_prompt: Option<String>,
    #[schemars(length(min = 1, max = 80))]
    pub temperament: Option<String>,
    #[serde(default, deserialize_with = "deserialize_names")]
    pub skills: Option<Vec<String>>,
    pub icon: Option<String>,
    pub color: Option<String>,
    pub avatar: Option<BotAvatarSpec>,
    pub inbox_enabled: Option<bool>,
    pub model_tier: Option<ModelTierArg>,
    #[schemars(length(max = 120))]
    pub profile_id: Option<String>,
    #[schemars(length(max = 120))]
    pub model: Option<String>,
    pub effort: Option<EffortArg>,
}

impl ManageBotsArgs {
    fn validate_action(&self, ctx: &ToolContext) -> Result<()> {
        if !matches!(self.action, ManageBotsAction::Search)
            && (self.query.is_some() || self.offset.is_some())
        {
            return Err(AppError::Validation(
                "query and offset are only for search".into(),
            ));
        }
        if matches!(self.action, ManageBotsAction::Search) && self.bot_id.is_some() {
            return Err(AppError::Validation(
                "Use query to search by name, role or skill".into(),
            ));
        }
        let edits = self.display_name.is_some()
            || self.team_role.is_some()
            || self.description.is_some()
            || self.system_prompt.is_some()
            || self.temperament.is_some()
            || self.skills.is_some()
            || self.icon.is_some()
            || self.color.is_some()
            || self.avatar.is_some()
            || self.inbox_enabled.is_some()
            || self.model_tier.is_some()
            || self.profile_id.is_some()
            || self.model.is_some()
            || self.effort.is_some();
        if self.expected_revision.is_some() && !matches!(self.action, ManageBotsAction::Update) {
            return Err(AppError::Validation(
                "expected_revision is only for update".into(),
            ));
        }
        match self.action {
            ManageBotsAction::Create | ManageBotsAction::Propose => {
                if let Some(slug) = &self.slug {
                    if slug.is_empty()
                        || crate::team_ops::normalize_agent_name(slug) != *slug
                        || uuid::Uuid::try_parse(slug).is_ok()
                        || matches!(slug.as_str(), "main" | "desktop")
                    {
                        return Err(AppError::Validation(
                            "Use an unused lowercase ASCII slug like minh-research, distinct from main, desktop and UUIDs".into(),
                        ));
                    }
                }
            }
            ManageBotsAction::Update => {
                // Peer review checks for an empty change after protecting Main and the actor.
                // Other callers must reach the authorization check before this diagnostic.
                if !edits && is_operator_turn(ctx) {
                    return Err(AppError::Validation(
                        "update requires at least one profile field".into(),
                    ));
                }
                if self
                    .display_name
                    .as_deref()
                    .is_some_and(|name| name.trim().is_empty())
                {
                    return Err(AppError::Validation("display_name cannot be blank".into()));
                }
            }
            _ if edits => {
                return Err(AppError::Validation(
                    "profile fields are only for create or update".into(),
                ))
            }
            ManageBotsAction::List if self.bot_id.is_some() => {
                return Err(AppError::Validation("use get for one bot".into()))
            }
            _ => {}
        }
        Ok(())
    }
}

pub struct ManageBotsTool {
    admin: BotAdmin,
}

impl ManageBotsTool {
    pub fn new(admin: BotAdmin) -> Self {
        Self { admin }
    }
}

#[async_trait]
impl TypedTool for ManageBotsTool {
    type Args = ManageBotsArgs;
    type Output = Value;

    const SPEC: &'static crate::tool_catalog::ToolSpec = &crate::tool_catalog::MANAGE_BOTS;

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(Self::SPEC.name, ToolCategory::Registered)
    }

    fn concurrency_safe_for_args(&self, args: &Value) -> bool {
        matches!(
            args.get("action").and_then(Value::as_str),
            Some("search" | "list" | "list_agents" | "get" | "get_agent")
        )
    }

    fn offered(&self, ctx: &ToolContext) -> bool {
        offers_roster(ctx) || offers_search(ctx)
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        if !matches!(args.action, ManageBotsAction::Search) && !offers_roster(ctx) {
            return Err(AppError::forbidden(
                "roster_unavailable",
                "The roster is unavailable here.",
            ));
        }
        args.validate_action(ctx)?;
        if args.slug.is_some()
            && (!matches!(
                args.action,
                ManageBotsAction::Create | ManageBotsAction::Propose
            ) || args.bot_id.is_some())
        {
            return Err(AppError::Validation(
                "Use slug only for create, without bot_id".into(),
            ));
        }
        if args.bot_ids.is_some() && !matches!(args.action, ManageBotsAction::Delete) {
            return Err(AppError::Validation(
                "bot_ids is only for batch deletion".into(),
            ));
        }
        if args.proposal_id.is_some()
            != matches!(
                args.action,
                ManageBotsAction::Approve | ManageBotsAction::Reject
            )
        {
            return Err(AppError::Validation(
                "Supply proposal_id only for approve or reject".into(),
            ));
        }
        match args.action {
            ManageBotsAction::Search => {
                search(ctx, &self.admin.pool, args.query.as_deref(), args.offset).await
            }
            ManageBotsAction::Propose => {
                if args.bot_id.is_some()
                    || args.temperament.is_some()
                    || args.icon.is_some()
                    || args.color.is_some()
                    || args.avatar.is_some()
                    || args.inbox_enabled.is_some()
                    || args.model_tier.is_some()
                    || args.model.is_some()
                    || args.profile_id.is_some()
                    || args.effort.is_some()
                    || args.skills.is_some()
                {
                    return Err(AppError::Validation("Propose with slug, display_name, team_role, description and system_prompt only".into()));
                }
                self.admin
                    .propose(
                        ctx,
                        PersistTeammateInput {
                            name: require_non_empty(args.slug, "slug")?,
                            display_name: args.display_name,
                            team_role: args.team_role,
                            description: args.description,
                            system_prompt: args.system_prompt,
                            ..Default::default()
                        },
                    )
                    .await
            }
            ManageBotsAction::Proposals => self.admin.proposals(ctx).await,
            ManageBotsAction::Approve | ManageBotsAction::Reject => {
                self.admin
                    .decide_proposal(
                        ctx,
                        &require_non_empty(args.proposal_id, "proposal_id")?,
                        matches!(args.action, ManageBotsAction::Approve),
                    )
                    .await
            }
            ManageBotsAction::List => self.admin.list_roster().await,
            ManageBotsAction::Delete => {
                let ids = match (args.bot_id, args.bot_ids) {
                    (Some(id), None) => vec![id],
                    (None, Some(ids)) if !ids.is_empty() => ids,
                    _ => {
                        return Err(AppError::Validation(
                            "Supply either bot_id or a nonempty bot_ids list".into(),
                        ))
                    }
                };
                self.admin.delete(ctx, &ids).await?;
                Ok(json!({"deleted":true,"bot_ids":ids,"agent_ids":ids}))
            }
            ManageBotsAction::Get => {
                let id = require_non_empty(args.bot_id, "bot_id")?;
                if is_operator_turn(ctx) {
                    self.admin.get(ctx, &id).await
                } else {
                    self.admin.get_roster(&id).await
                }
            }
            ManageBotsAction::Resume => {
                let id = require_non_empty(args.bot_id, "bot_id")?;
                self.admin.resume(ctx, &id).await?;
                Ok(json!({"resumed":true,"bot_id":id,"agent_id":id}))
            }
            ManageBotsAction::Create | ManageBotsAction::Update => {
                let is_create = matches!(args.action, ManageBotsAction::Create);
                let (bot, display_name, team_role) = if is_create {
                    // Older clients used bot_id/agent_id for the proposed address.
                    let slug = require_non_empty(args.slug.or(args.bot_id), "slug")?;
                    let display_name = require_non_empty(args.display_name, "display_name")?;
                    let team_role = require_non_empty(args.team_role, "team_role")?;
                    (slug, Some(display_name), Some(team_role))
                } else {
                    let bot_id = require_non_empty(args.bot_id, "bot_id")?;
                    (bot_id, args.display_name, args.team_role)
                };
                let input = PersistTeammateInput {
                    name: bot,
                    expected_revision: args.expected_revision,
                    display_name,
                    team_role,
                    description: args.description,
                    system_prompt: args.system_prompt,
                    temperament: args.temperament,
                    icon: args.icon,
                    skills: args.skills.map(|names| names.join(",")),
                    color: args.color,
                    avatar: args.avatar,
                    inbox_enabled: args.inbox_enabled,
                    profile_id: args.profile_id,
                    model: args.model,
                    model_tier: args.model_tier.map(|tier| tier.as_str().to_owned()),
                    effort: args.effort.map(|effort| effort.as_str().to_owned()),
                    ..PersistTeammateInput::default()
                };
                let saved = if matches!(args.action, ManageBotsAction::Create) {
                    self.admin.create(ctx, input).await?
                } else {
                    self.admin.update(ctx, input).await?
                };
                Ok(json!(saved))
            }
        }
    }
}

pub(crate) fn offers_roster(ctx: &ToolContext) -> bool {
    !crate::channel_turn::serves_telegram(ctx)
        && !ctx.is_task()
        && !ctx
            .operator_chat_id
            .as_deref()
            .is_some_and(|id| id.starts_with("telegram-dm:"))
        && ctx.turn != crate::caller::TurnAuthority::Background
}

pub(crate) fn offers_search(ctx: &ToolContext) -> bool {
    let task = ctx.is_task();
    ctx.delegation_depth == 0
        && ctx.loop_id.is_none()
        && !ctx.actor_id.is_empty()
        && ctx.telegram_card_dm_id.is_none()
        && ((!crate::channel_turn::serves_telegram(ctx)
            && !ctx
                .operator_chat_id
                .as_deref()
                .is_some_and(|id| id.starts_with("telegram-dm:")))
            || ctx.channel_receipt_id.is_some()
            || ctx.operator_chat_id.as_deref().is_some_and(|id| {
                crate::operator_chat::is_dm(ctx.actor(), id)
                    && ctx.conversation_id.as_deref() == Some(id)
            }))
        && (ctx.turn == TurnAuthority::Background) == task
}

pub(crate) async fn search(
    ctx: &ToolContext,
    pool: &Arc<SqlitePool>,
    query: Option<&str>,
    offset: Option<usize>,
) -> Result<Value> {
    if !offers_search(ctx) {
        return Err(denied());
    }
    let mut channel = crate::channel_turn::channel_of_context(ctx);
    let lease;
    let group = if ctx.is_task() {
        lease = TaskStore::new(pool.clone()).current_lease(ctx).await?;
        if !crate::tasks::media::task_tools(pool, &lease.task)
            .await?
            .contains(&crate::tool_catalog::MANAGE_BOTS.name)
        {
            return Err(denied());
        }
        let origin = &lease.task.origin;
        if matches!(origin.channel.as_str(), "channel" | "telegram_dm") {
            crate::tasks::access::ensure_member(pool, origin, ctx.actor()).await?;
            channel = (origin.channel == "channel").then(|| origin.conversation_id.clone());
        }
        (origin.channel == "group").then_some(origin.conversation_id.as_str())
    } else if crate::channel_turn::serves_telegram(ctx) {
        if let Some(id) = &channel {
            if !crate::action_origin::channel_request_is_from_operator(ctx, id).await {
                return Err(denied());
            }
        }
        crate::tasks::access::external_origin(
            pool,
            ctx,
            ctx.actor(),
            ctx.conversation_id.as_deref().ok_or_else(denied)?,
        )
        .await?;
        None
    } else {
        origin_of_conversation(ctx.conversation_id.as_deref())
            .and_then(group_of_conversation)
            .or_else(|| group_of_conversation(&ctx.root_chat.as_ref()?.conversation_id))
    };
    search_teammates(
        pool,
        &ctx.actor_id,
        group,
        channel.as_deref(),
        query.unwrap_or_default(),
        offset.unwrap_or_default(),
    )
    .await
}

#[cfg(test)]
#[path = "manage_bots_search_tests.rs"]
mod search_tests;

#[cfg(test)]
#[path = "manage_bots_tests.rs"]
mod tests;
