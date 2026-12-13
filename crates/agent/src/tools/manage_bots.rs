use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

use rushdino_common::Result;

use super::{
    arg_types::{deserialize_names, EffortArg, ModelTierArg},
    require_non_empty,
};
use crate::{
    agent_manager::BotAvatarSpec,
    team_ops::{is_main_operator_turn, BotAdmin, PersistTeammateInput},
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
};

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ManageBotsAction {
    /// Add a new bot; it greets the operator first.
    Create,
    /// Change a bot; fields you leave out keep their value.
    Update,
    /// Set whom a bot reports to.
    SetReportsTo,
}

#[derive(Deserialize, JsonSchema)]
pub struct ManageBotsArgs {
    pub action: ManageBotsAction,
    /// Bot id, a lowercase slug such as `minh-researcher`
    pub agent_id: String,
    /// Name shown to people
    pub display_name: Option<String>,
    /// What the bot does
    pub description: Option<String>,
    /// Personality and instructions, without the bot's name (empty string clears)
    pub system_prompt: Option<String>,
    /// The bot's own rules (empty string clears)
    pub rules: Option<String>,
    /// Skill names (an empty list clears)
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
    /// Manager bot id; `main` puts the bot directly under Main
    pub reports_to: Option<String>,
}

/// Main's tool for adding and changing bots from one of the operator's chats.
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
        "Add a bot to the team, change a bot's definition, or set whom a bot reports to."
    }

    fn offered(&self, ctx: &ToolContext) -> bool {
        is_main_operator_turn(ctx)
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        let bot = require_non_empty(Some(args.agent_id), "agent_id")?;
        let reports_to = args.reports_to;
        let input = PersistTeammateInput {
            name: bot,
            display_name: args.display_name,
            description: args.description,
            system_prompt: args.system_prompt,
            rules: args.rules,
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
        match args.action {
            ManageBotsAction::Create => Ok(json!(
                self.admin.create(ctx, input, reports_to.as_deref()).await?
            )),
            ManageBotsAction::Update => Ok(json!(
                self.admin.update(ctx, input, reports_to.as_deref()).await?
            )),
            ManageBotsAction::SetReportsTo => {
                let (bot, manager) = self
                    .admin
                    .set_reports_to(ctx, &input.name, reports_to.as_deref())
                    .await?;
                Ok(json!({ "agent": bot, "reports_to": manager }))
            }
        }
    }
}

#[cfg(test)]
#[path = "manage_bots_tests.rs"]
mod tests;
