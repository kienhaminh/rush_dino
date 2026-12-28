//! `channel_memory` and `channel_roles`: what bots may change about outside channels
//! (docs/features/channels.md). The rules live in `crate::channels`; these only adapt.

use std::sync::Arc;

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::SqlitePool;

use rushdino_agent::{
    caller::TurnAuthority, channel_turn::channel_of_context, tool_contract::snake_case_keys,
    ToolCategory, ToolContext, ToolMetadata, TypedTool,
};
use rushdino_common::{AppError, Result};

use super::require_non_empty;
use crate::channels::{
    change_memory, channel_operator_ids, ensure_roles_caller, list_channels_for_operator,
    people_for_operator, platform_operator_ids, read_memory, set_person_for_operator,
    set_seat_for_operator, ChannelPlatformSlot, MemoryChange, MemoryKind,
};

pub struct ChannelMemoryTool {
    pool: Arc<SqlitePool>,
    platforms: ChannelPlatformSlot,
}

impl ChannelMemoryTool {
    pub fn new(pool: Arc<SqlitePool>, platforms: ChannelPlatformSlot) -> Self {
        Self { pool, platforms }
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChannelMemoryAction {
    /// The memory as it is now.
    Read,
    /// A new item of `kind` with `text`.
    Add,
    /// Rewrite item `item_id` as `text`.
    Update,
    /// Drop item `item_id`.
    Remove,
    /// Set the chat's one-line headline to `text`.
    Headline,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChannelMemoryArgs {
    pub action: ChannelMemoryAction,
    /// What the new item records (`add`)
    #[serde(default)]
    pub kind: Option<MemoryKind>,
    /// One short plain-text item in your own words (`add`, `update`, at most 300 characters), or
    /// the headline (`headline`, at most 80)
    #[serde(default)]
    pub text: Option<String>,
    /// The item's id, as the memory lists it (`update`, `remove`)
    #[serde(default)]
    pub item_id: Option<String>,
    /// The message id in this chat the change comes from; leave it out when it is the message
    /// that started this turn
    #[serde(default)]
    pub source_message_id: Option<String>,
}

#[async_trait]
impl TypedTool for ChannelMemoryTool {
    type Args = ChannelMemoryArgs;
    type Output = Value;

    const SPEC: &'static rushdino_agent::tool_catalog::ToolSpec =
        &rushdino_agent::tool_catalog::CHANNEL_MEMORY;

    fn action_scope(&self, _args: &serde_json::Value) -> rushdino_agent::ActionScope {
        rushdino_agent::ActionScope::Conversation
    }

    /// Returns what bots wrote from messages people sent in outside chats.
    fn returns_outside_content(&self, _args: &serde_json::Value) -> bool {
        true
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::server_core(Self::SPEC.name, ToolCategory::Messaging)
    }

    fn concurrency_safe_for_args(&self, args: &Value) -> bool {
        args.get("action").and_then(Value::as_str) == Some("read")
    }

    fn offered(&self, ctx: &ToolContext) -> bool {
        ctx.turn != TurnAuthority::Background && channel_of_context(ctx).is_some()
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        let pool = self.pool.as_ref();
        let change = match args.action {
            ChannelMemoryAction::Read => {
                return Ok(snake_case_keys(json!(read_memory(pool, ctx).await?)))
            }
            ChannelMemoryAction::Add => MemoryChange::Add {
                kind: args
                    .kind
                    .ok_or_else(|| AppError::Validation("kind is required to add".into()))?,
                text: require_non_empty(args.text, "text")?,
                source_message_id: args.source_message_id,
            },
            ChannelMemoryAction::Update => MemoryChange::Update {
                item_id: require_non_empty(args.item_id, "item_id")?,
                text: require_non_empty(args.text, "text")?,
                source_message_id: args.source_message_id,
            },
            ChannelMemoryAction::Remove => MemoryChange::Remove {
                item_id: require_non_empty(args.item_id, "item_id")?,
                source_message_id: args.source_message_id,
            },
            ChannelMemoryAction::Headline => MemoryChange::Headline {
                text: require_non_empty(args.text, "text")?,
            },
        };
        let platforms = self.platforms.get().map(Arc::as_ref);
        Ok(snake_case_keys(json!(
            change_memory(pool, platforms, ctx, change).await?
        )))
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChannelRolesAction {
    /// Outside channels with their seated bots.
    List,
    /// The people who wrote in `channel_id`.
    People,
    /// Set `bot_id`'s seat in `channel_id` to `role`; a new lead replaces the old one.
    SetSeat,
    /// Set the platform-wide `role` of the person `platform` and `user_id` name.
    SetPerson,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChannelRole {
    Lead,
    Member,
    Observer,
    Staff,
    Customer,
    Blocked,
}

impl ChannelRole {
    fn as_str(&self) -> &'static str {
        match self {
            Self::Lead => "lead",
            Self::Member => "member",
            Self::Observer => "observer",
            Self::Staff => "staff",
            Self::Customer => "customer",
            Self::Blocked => "blocked",
        }
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChannelRolesArgs {
    pub action: ChannelRolesAction,
    /// Channel id (`people`, `set_seat`)
    #[serde(default)]
    pub channel_id: Option<String>,
    /// The seated bot's id (`set_seat`)
    #[serde(default)]
    pub bot_id: Option<String>,
    /// The person's platform, as `people` lists it (`set_person`)
    #[serde(default)]
    pub platform: Option<String>,
    /// The person's platform user id, as `people` lists it (`set_person`)
    #[serde(default, alias = "user_id")]
    pub platform_user_id: Option<String>,
    /// `lead`, `member` or `observer` (`set_seat`); `staff`, `customer` or `blocked` (`set_person`)
    #[serde(default)]
    pub role: Option<ChannelRole>,
}

pub struct ChannelRolesTool {
    pool: Arc<SqlitePool>,
    platforms: ChannelPlatformSlot,
}

impl ChannelRolesTool {
    pub fn new(pool: Arc<SqlitePool>, platforms: ChannelPlatformSlot) -> Self {
        Self { pool, platforms }
    }
}

#[async_trait]
impl TypedTool for ChannelRolesTool {
    type Args = ChannelRolesArgs;
    type Output = Value;

    const SPEC: &'static rushdino_agent::tool_catalog::ToolSpec =
        &rushdino_agent::tool_catalog::CHANNEL_ROLES;

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::server_core(Self::SPEC.name, ToolCategory::Messaging)
    }

    fn concurrency_safe_for_args(&self, args: &Value) -> bool {
        matches!(
            args.get("action").and_then(Value::as_str),
            Some("list" | "people")
        )
    }

    fn offered(&self, ctx: &ToolContext) -> bool {
        ensure_roles_caller(ctx).is_ok()
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        let pool = self.pool.as_ref();
        match args.action {
            ChannelRolesAction::List => {
                Ok(json!({ "channels": list_channels_for_operator(pool, ctx).await? }))
            }
            ChannelRolesAction::People => {
                // Refuse before looking anything up, so a refused caller learns nothing.
                ensure_roles_caller(ctx)?;
                let channel_id = require_non_empty(args.channel_id, "channel_id")?;
                let platforms = self.platforms.get().map(Arc::as_ref);
                let operators = channel_operator_ids(pool, platforms, &channel_id).await?;
                Ok(json!({
                    "people": people_for_operator(pool, ctx, &channel_id, &operators).await?
                }))
            }
            ChannelRolesAction::SetSeat => {
                let channel_id = require_non_empty(args.channel_id, "channel_id")?;
                let bot_id = require_non_empty(args.bot_id, "bot_id")?;
                let role = required_role(args.role)?;
                Ok(json!(
                    set_seat_for_operator(pool, ctx, &channel_id, &bot_id, role).await?
                ))
            }
            ChannelRolesAction::SetPerson => {
                ensure_roles_caller(ctx)?;
                let platform = require_non_empty(args.platform, "platform")?;
                let platform_user_id =
                    require_non_empty(args.platform_user_id, "platform_user_id")?;
                let role = required_role(args.role)?;
                let platforms = self.platforms.get().map(Arc::as_ref);
                let operators = platform_operator_ids(pool, platforms, &platform).await?;
                Ok(json!(
                    set_person_for_operator(
                        pool,
                        ctx,
                        &platform,
                        &platform_user_id,
                        role,
                        &operators
                    )
                    .await?
                ))
            }
        }
    }
}

fn required_role(role: Option<ChannelRole>) -> Result<&'static str> {
    role.as_ref()
        .map(ChannelRole::as_str)
        .ok_or_else(|| AppError::Validation("role is required".into()))
}

#[cfg(test)]
#[path = "channels_tests.rs"]
mod tests;
