use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

use rushdino_common::{AppError, Result};

use super::{
    arg_types::{deserialize_names, EffortArg, ModelTierArg},
    require_non_empty,
};
use crate::{
    agent_manager::BotAvatarSpec,
    team_ops::{is_main_operator_turn, is_peer_operator_turn, BotAdmin, PersistTeammateInput},
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
};

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ManageBotsAction {
    /// List Main and teammates, including descriptions, claim tags, auto-pause state and assigned skill names.
    #[serde(alias = "list_agents")]
    List,
    /// Read a bot's profile (editable personality, rules and role on direct desktop requests).
    #[serde(alias = "get_agent")]
    Get,
    /// What every bot is doing now, and requests waiting between bots.
    #[serde(alias = "team_now")]
    TeamStatus,
    /// Add a new bot; it greets the operator first.
    Create,
    /// Change a bot; fields you leave out keep their value.
    Update,
    /// Set whom a bot reports to.
    SetReportsTo,
    /// Clear a peer's automatic pause only when directly requested.
    Resume,
    /// Remove peers, their private workspaces, and their private 1-1 chat history. Shared group and channel history is kept. Use exact IDs from manage_bots list.
    Delete,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ManageBotsArgs {
    pub action: ManageBotsAction,
    /// Create only. Short address such as `minh-researcher`. The server assigns the UUID.
    pub slug: Option<String>,
    /// Existing bot UUID from manage_bots list
    #[serde(alias = "agent_id")]
    pub bot_id: Option<String>,
    /// For a batch delete, supply all exact peer IDs here instead of bot_id. Exclude main and yourself.
    #[serde(alias = "agent_ids")]
    pub bot_ids: Option<Vec<String>>,
    /// Name shown to people
    pub display_name: Option<String>,
    /// Short team-visible label. Keep private instructions out.
    pub description: Option<String>,
    /// Concise personality, omitting the generated name (empty string clears)
    pub system_prompt: Option<String>,
    /// Lasting role in English. Cover owned work, relevant sources, independent decisions,
    /// handoffs and when to escalate. Keep unrelated rules on update. Empty string clears.
    pub rules: Option<String>,
    /// Optional permanent personality trait at creation
    pub temperament: Option<String>,
    /// Optional exact installed skill names from skill_search. Omit if unknown. An empty list clears.
    #[serde(default, deserialize_with = "deserialize_names")]
    pub skills: Option<Vec<String>>,
    /// Emoji icon
    pub icon: Option<String>,
    /// Accent color (empty string clears)
    pub color: Option<String>,
    pub avatar: Option<BotAvatarSpec>,
    /// Tags of board work the bot picks up (an empty list clears)
    #[serde(default, deserialize_with = "deserialize_names")]
    pub claim_tags: Option<Vec<String>>,
    /// Whether the bot takes work from other bots
    pub inbox_enabled: Option<bool>,
    pub model_tier: Option<ModelTierArg>,
    /// Provider profile id (empty string clears)
    pub profile_id: Option<String>,
    /// Pinned model id (empty string clears)
    pub model: Option<String>,
    pub effort: Option<EffortArg>,
    /// Manager UUID from the roster. Use `main` for Main.
    pub reports_to: Option<String>,
}

/// Peer profile management is scoped to other bots in a direct desktop chat.
pub(crate) fn peer_actions(def: &mut rushdino_providers::types::ToolDefinition) {
    let peer = &crate::tool_catalog::MANAGE_BOTS_PEER;
    def.description = peer.description.into();
    def.parameters = peer.parameters.clone();
}

/// Non-operator internal turns get read-only roster lookup only.
pub(crate) fn roster_actions(def: &mut rushdino_providers::types::ToolDefinition) {
    let roster = &crate::tool_catalog::MANAGE_BOTS_ROSTER;
    def.description = roster.description.into();
    def.parameters = roster.parameters.clone();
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
            Some("list" | "list_agents" | "get" | "get_agent" | "team_status" | "team_now")
        )
    }

    fn offered(&self, ctx: &ToolContext) -> bool {
        crate::channel_turn::channel_of_context(ctx).is_none()
            && ctx.telegram_card_dm_id.is_none()
            && !ctx
                .conversation_id
                .as_deref()
                .is_some_and(|id| id.starts_with("telegram-dm:"))
            && !ctx
                .operator_chat_id
                .as_deref()
                .is_some_and(|id| id.starts_with("telegram-dm:"))
            && ctx.turn != crate::caller::TurnAuthority::Background
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        if args.slug.is_some()
            && (!matches!(args.action, ManageBotsAction::Create) || args.bot_id.is_some())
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
        match args.action {
            ManageBotsAction::List => self.admin.list_roster().await,
            ManageBotsAction::TeamStatus => self.admin.team_status().await,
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
                if is_main_operator_turn(ctx) || is_peer_operator_turn(ctx) {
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
            ManageBotsAction::SetReportsTo => {
                let id = require_non_empty(args.bot_id, "bot_id")?;
                let (bot, manager) = self
                    .admin
                    .set_reports_to(ctx, &id, args.reports_to.as_deref())
                    .await?;
                Ok(json!({ "agent": bot, "reports_to": manager }))
            }
            ManageBotsAction::Create | ManageBotsAction::Update => {
                let bot = if matches!(args.action, ManageBotsAction::Create) {
                    // Older clients used bot_id/agent_id for the proposed address.
                    require_non_empty(args.slug.or(args.bot_id), "slug")?
                } else {
                    require_non_empty(args.bot_id, "bot_id")?
                };
                let reports_to = args.reports_to;
                let input = PersistTeammateInput {
                    name: bot,
                    display_name: args.display_name,
                    description: args.description,
                    system_prompt: args.system_prompt,
                    rules: args.rules,
                    temperament: args.temperament,
                    icon: args.icon,
                    skills: args.skills.map(|names| names.join(",")),
                    color: args.color,
                    avatar: args.avatar,
                    inbox_enabled: args.inbox_enabled,
                    claim_tags: args.claim_tags.map(|names| names.join(",")),
                    profile_id: args.profile_id,
                    model: args.model,
                    model_tier: args.model_tier.map(|tier| tier.as_str().to_owned()),
                    effort: args.effort.map(|effort| effort.as_str().to_owned()),
                    ..PersistTeammateInput::default()
                };
                let saved = if matches!(args.action, ManageBotsAction::Create) {
                    self.admin.create(ctx, input, reports_to.as_deref()).await?
                } else {
                    self.admin.update(ctx, input, reports_to.as_deref()).await?
                };
                Ok(json!(saved))
            }
        }
    }
}

#[cfg(test)]
#[path = "manage_bots_tests.rs"]
mod tests;
