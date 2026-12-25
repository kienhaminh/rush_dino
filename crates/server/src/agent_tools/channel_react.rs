//! `channel_react`: a speaking bot reacts to the human message that triggered its Telegram turn.
//! The rules live in `crate::channels::reaction`.

use std::sync::Arc;

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::SqlitePool;

use rushdino_agent::{caller::TurnAuthority, ToolCategory, ToolContext, ToolMetadata, TypedTool};
use rushdino_common::Result;

use crate::channels::{reaction::react_to_turn_message, ChannelPlatformSlot};

pub(super) struct ChannelReactTool {
    pool: Arc<SqlitePool>,
    platforms: ChannelPlatformSlot,
}

impl ChannelReactTool {
    pub(super) fn new(pool: Arc<SqlitePool>, platforms: ChannelPlatformSlot) -> Self {
        Self { pool, platforms }
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ChannelReactArgs {
    /// One standard Telegram reaction emoji, for example 👍, ❤, 🎉, 🤔 or 👏.
    emoji: String,
}

#[async_trait]
impl TypedTool for ChannelReactTool {
    type Args = ChannelReactArgs;
    type Output = Value;

    const SPEC: &'static rushdino_agent::tool_catalog::ToolSpec =
        &rushdino_agent::tool_catalog::CHANNEL_REACT;

    fn action_scope(&self, _args: &Value) -> rushdino_agent::ActionScope {
        rushdino_agent::ActionScope::Conversation
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::server_core(Self::SPEC.name, ToolCategory::Messaging)
            .with_max_calls_per_turn(1)
    }

    fn offered(&self, ctx: &ToolContext) -> bool {
        ctx.channel_group
            && ctx.channel_receipt_id.is_some()
            && ctx.turn != TurnAuthority::Background
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Value> {
        let emoji =
            react_to_turn_message(self.pool.as_ref(), &self.platforms, ctx, &args.emoji).await?;
        Ok(json!({ "reacted": emoji }))
    }
}
