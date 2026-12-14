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
    /// Read the editable personality, rules and role before revising them.
    Get,
    /// Add a new bot; it greets the operator first.
    Create,
    /// Change a bot; fields you leave out keep their value.
    Update,
    /// Set whom a bot reports to.
    SetReportsTo,
    /// Clear a peer's automatic pause only when directly requested.
    Resume,
    /// Remove peers and their private workspaces. Use exact IDs from team_tasks list_agents.
    Delete,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ManageBotsArgs {
    pub action: ManageBotsAction,
    /// Create only. Short address such as `minh-researcher`. The server assigns the UUID.
    pub slug: Option<String>,
    /// Existing bot UUID from team_tasks list_agents
    pub agent_id: Option<String>,
    /// For a batch delete, supply all exact peer IDs here instead of agent_id. Exclude main and yourself.
    pub agent_ids: Option<Vec<String>>,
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
    def.description = "Manage other teammates on direct desktop requests. Protect Main and yourself. Use exact IDs from team_tasks list_agents. Infer duties, skills and claim_tags for new roles. Read get before editing and preserve unrelated rules. Use message_agent for one-off work. Delete clearly requested peers in one call without reconfirming. Clarify ambiguous targets.".into();
    let fields = &mut def.parameters["properties"];
    if let Some(properties) = fields.as_object_mut() {
        properties.retain(|name, _| {
            matches!(
                name.as_str(),
                "action"
                    | "slug"
                    | "agent_id"
                    | "agent_ids"
                    | "display_name"
                    | "description"
                    | "system_prompt"
                    | "rules"
                    | "temperament"
                    | "skills"
                    | "claim_tags"
                    | "icon"
                    | "color"
                    | "avatar"
            )
        });
        properties.insert(
            "action".to_owned(),
            json!({"type":"string","enum":["get","create","update","delete"]}),
        );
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

    fn name(&self) -> &str {
        "manage_bots"
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin("manage_bots", ToolCategory::Registered)
    }

    fn description(&self) -> &str {
        "Manage bots on direct desktop requests. Check team_tasks list_agents before creating. \
         For create, send slug and display_name, with duties in rules. Assign only verified skill names. \
         For a team, infer rules, claim_tags and reports_to \
         for each role. Create managers first. Read get before changing lasting duties. Route one-off \
         work via team_tasks or message_agent. Roles share enabled tools and cannot grant admin rights. \
         Delete clearly requested peers in one call without reconfirming. Clarify ambiguous targets."
    }

    fn offered(&self, ctx: &ToolContext) -> bool {
        is_main_operator_turn(ctx) || is_peer_operator_turn(ctx)
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        if args.slug.is_some()
            && (!matches!(args.action, ManageBotsAction::Create) || args.agent_id.is_some())
        {
            return Err(AppError::Validation(
                "Use slug only for create, without agent_id".into(),
            ));
        }
        if args.agent_ids.is_some() && !matches!(args.action, ManageBotsAction::Delete) {
            return Err(AppError::Validation(
                "agent_ids is only for batch deletion".into(),
            ));
        }
        match args.action {
            ManageBotsAction::Delete => {
                let ids = match (args.agent_id, args.agent_ids) {
                    (Some(id), None) => vec![id],
                    (None, Some(ids)) if !ids.is_empty() => ids,
                    _ => {
                        return Err(AppError::Validation(
                            "Supply either agent_id or a nonempty agent_ids list".into(),
                        ))
                    }
                };
                self.admin.delete(ctx, &ids).await?;
                Ok(json!({"deleted":true,"agent_ids":ids}))
            }
            ManageBotsAction::Get => {
                let id = require_non_empty(args.agent_id, "agent_id")?;
                self.admin.get(ctx, &id).await
            }
            ManageBotsAction::Resume => {
                let id = require_non_empty(args.agent_id, "agent_id")?;
                self.admin.resume(ctx, &id).await?;
                Ok(json!({"resumed":true,"agent_id":id}))
            }
            ManageBotsAction::SetReportsTo => {
                let id = require_non_empty(args.agent_id, "agent_id")?;
                let (bot, manager) = self
                    .admin
                    .set_reports_to(ctx, &id, args.reports_to.as_deref())
                    .await?;
                Ok(json!({ "agent": bot, "reports_to": manager }))
            }
            ManageBotsAction::Create | ManageBotsAction::Update => {
                let bot = if matches!(args.action, ManageBotsAction::Create) {
                    // Older clients used agent_id for the proposed address.
                    require_non_empty(args.slug.or(args.agent_id), "slug")?
                } else {
                    require_non_empty(args.agent_id, "agent_id")?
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
