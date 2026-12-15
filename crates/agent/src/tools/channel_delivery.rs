//! `channel_delivery`: choose how this channel turn's final public message is delivered. The
//! rules live in `crate::channel_receipt`.

use std::sync::Arc;

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::SqlitePool;

use rushdino_common::Result;

use crate::{
    channel_receipt::save_delivery_choice,
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
};

pub struct ChannelDeliveryTool {
    pool: Arc<SqlitePool>,
}

impl ChannelDeliveryTool {
    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self { pool }
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChannelDeliveryArgs {
    /// Bot ID to invite to speak next; omit to end the bot exchange.
    #[serde(default)]
    pub next_bot_id: Option<String>,
    /// Telegram message ID to reply to in this same group or topic; omit for a plain post.
    #[serde(default)]
    pub reply_to_message_id: Option<String>,
}

#[async_trait]
impl TypedTool for ChannelDeliveryTool {
    type Args = ChannelDeliveryArgs;
    type Output = Value;

    const SPEC: &'static crate::tool_catalog::ToolSpec = &crate::tool_catalog::CHANNEL_DELIVERY;

    fn action_scope(&self, _args: &serde_json::Value) -> crate::ActionScope {
        crate::ActionScope::Conversation
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(Self::SPEC.name, ToolCategory::Messaging)
    }

    fn offered(&self, ctx: &ToolContext) -> bool {
        ctx.channel_group && ctx.channel_receipt_id.is_some()
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Value> {
        save_delivery_choice(
            self.pool.as_ref(),
            ctx,
            args.next_bot_id.as_deref(),
            args.reply_to_message_id.as_deref(),
        )
        .await?;
        Ok(json!({
            "saved": true,
            "next_bot_id": args.next_bot_id,
            "reply_to_message_id": args.reply_to_message_id,
        }))
    }
}

#[cfg(test)]
#[path = "channel_delivery_tests.rs"]
mod tests;
