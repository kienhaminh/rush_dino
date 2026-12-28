//! Channel memory and `channel_roles`: what bots may change about outside channels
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

pub struct ChatMemory {
    pool: Arc<SqlitePool>,
    platforms: ChannelPlatformSlot,
}

impl ChatMemory {
    pub fn new(pool: Arc<SqlitePool>, platforms: ChannelPlatformSlot) -> Self {
        Self { pool, platforms }
    }
}

#[async_trait]
impl rushdino_agent::tool_registry::ChannelMemory for ChatMemory {
    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<String> {
        if ctx.turn == TurnAuthority::Background || channel_of_context(ctx).is_none() {
            return Err(AppError::forbidden(
                "channel_memory_scope",
                "Only available in this chat",
            ));
        }
        if (ctx.read_only || ctx.is_task()) && args["action"] != "search" {
            return Err(AppError::forbidden(
                "channel_memory_read_only",
                "Task and read-only turns cannot change chat memory",
            ));
        }
        let pool = self.pool.as_ref();
        let field = |key: &str| args[key].as_str().map(str::to_owned);
        let source_message_id = field("source_message_id");
        let change = match args["action"].as_str() {
            Some("search") => {
                let mut view = read_memory(pool, ctx).await?;
                if let Some(query) = field("query") {
                    let query = query.trim().to_lowercase();
                    view.items
                        .retain(|item| item.text.to_lowercase().contains(&query));
                }
                return Ok(snake_case_keys(json!(view)).to_string());
            }
            Some("save") if args["kind"] == "headline" => MemoryChange::Headline {
                text: require_non_empty(field("content"), "content")?,
            },
            Some("save") => MemoryChange::Add {
                kind: serde_json::from_value::<MemoryKind>(args["kind"].clone())
                    .map_err(|_| AppError::Validation("Choose a valid chat memory kind".into()))?,
                text: require_non_empty(field("content"), "content")?,
                source_message_id,
            },
            Some("update") => MemoryChange::Update {
                item_id: require_non_empty(field("id"), "id")?,
                text: require_non_empty(field("content"), "content")?,
                source_message_id,
            },
            Some("forget") => MemoryChange::Remove {
                item_id: require_non_empty(field("id"), "id")?,
                source_message_id,
            },
            _ => return Err(AppError::Validation("Unknown chat memory action".into())),
        };
        let platforms = self.platforms.get().map(Arc::as_ref);
        Ok(snake_case_keys(json!(change_memory(pool, platforms, ctx, change).await?)).to_string())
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
