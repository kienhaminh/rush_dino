//! Choose how this channel turn's final public message is delivered.

use std::sync::Arc;

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use sqlx::SqlitePool;

use rushdino_common::{AppError, Result};

use crate::{
    channel_turn::channel_of_context,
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
    type Output = String;

    fn name(&self) -> &str {
        "channel_delivery"
    }

    fn action_scope(&self, _args: &serde_json::Value) -> crate::ActionScope {
        crate::ActionScope::Conversation
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin("channel_delivery", ToolCategory::Messaging)
    }

    fn description(&self) -> &str {
        "Choose delivery for your final public message in this Telegram group or topic. Optionally set next_bot_id to invite a seated bot to speak next and reply_to_message_id to reply to a visible message. Both options are independent. Call with no options for a plain message that ends the bot exchange. This does not post a separate message; the latest choice replaces the previous one."
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<String> {
        let invalid = |message: &str| AppError::Validation(message.to_owned());
        let receipt = ctx
            .channel_receipt_id
            .as_deref()
            .ok_or_else(|| invalid("channel_delivery requires a live channel turn"))?;
        let channel = channel_of_context(ctx)
            .ok_or_else(|| invalid("channel_delivery requires a channel context"))?;
        let actor = ctx.actor_id.as_str();
        let next = args.next_bot_id.as_deref();
        if next.is_some_and(|id| id.is_empty() || id.trim() != id || id == actor) {
            return Err(invalid("next_bot_id must name another eligible bot"));
        }
        let reply = args.reply_to_message_id.as_deref();
        if reply.is_some_and(|id| {
            id.is_empty()
                || !id.bytes().all(|b| b.is_ascii_digit())
                || id.parse::<i64>().ok().is_none_or(|n| n <= 0)
        }) {
            return Err(invalid(
                "reply_to_message_id must be a positive Telegram message ID",
            ));
        }
        // Keep validation and replacement under one writer lock so seat and channel changes
        // cannot race the saved choice.
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let live: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM channel_message_turns t
             JOIN channel_messages m ON m.id=t.inbound_id
             JOIN channels c ON c.id=m.channel_id
             JOIN channel_seats s ON s.channel_id=c.id AND s.bot_id=t.bot_id AND s.role IN ('lead','member')
             JOIN bots b ON b.id=t.bot_id AND (b.id='main' OR b.inbox_enabled=1)
             JOIN bot_telegram_connections conn ON conn.agent_id=b.id AND conn.enabled=1
             JOIN agent_messages a ON a.id=t.agent_message_id AND a.to_agent=t.bot_id
             WHERE t.agent_message_id=?1 AND t.bot_id=?2 AND c.id=?3
               AND a.from_agent='channel:' || c.id AND a.kind='request' AND a.loop_id IS NULL AND a.state='processing'
               AND c.platform='telegram' AND c.kind IN ('group','topic') AND c.state='active'
               AND m.error IS NULL AND ((m.direction='in' AND m.state='routed' AND NOT EXISTS
                 (SELECT 1 FROM channel_participants p WHERE p.platform='telegram' AND p.platform_user_id=m.sender_user_id AND p.role='blocked'))
                 OR (m.direction='out' AND m.state='sent' AND m.next_bot_id=t.bot_id
                     AND EXISTS (SELECT 1 FROM channel_messages root WHERE root.id=m.discussion_root_id
                         AND root.channel_id=c.id AND root.direction='in' AND root.state='routed'
                         AND NOT EXISTS (SELECT 1 FROM channel_participants p WHERE p.platform='telegram'
                             AND p.platform_user_id=root.sender_user_id AND p.role='blocked')))))"
        ).bind(receipt).bind(actor).bind(&channel).fetch_one(&mut *tx).await?;
        if !live {
            return Err(invalid(
                "channel_delivery requires an active eligible channel receipt",
            ));
        }
        if let Some(id) = next {
            let eligible: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM channel_seats s JOIN bots b ON b.id=s.bot_id
                 JOIN bot_telegram_connections conn ON conn.agent_id=b.id AND conn.enabled=1
                 WHERE s.channel_id=?1 AND s.bot_id=?2 AND s.role IN ('lead','member')
                   AND b.inbox_enabled=1)",
            )
            .bind(&channel)
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
            if !eligible {
                return Err(invalid(
                    "next_bot_id must name another enabled speaking bot seated in this channel",
                ));
            }
        }
        if let Some(id) = reply {
            let visible: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM telegram_group_dialogue WHERE channel_id=?1 AND platform_message_id=?2 AND message_number>0)"
            ).bind(&channel).bind(id).fetch_one(&mut *tx).await?;
            if !visible {
                return Err(invalid(
                    "reply_to_message_id must identify a visible public message in this channel",
                ));
            }
        }
        sqlx::query("INSERT INTO channel_delivery_choices (receipt_id,next_bot_id,reply_to_message_id) VALUES (?1,?2,?3)
                     ON CONFLICT(receipt_id) DO UPDATE SET next_bot_id=excluded.next_bot_id, reply_to_message_id=excluded.reply_to_message_id")
            .bind(receipt).bind(next).bind(reply).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok("Delivery choice saved for this turn's final public message.".to_owned())
    }
}

#[cfg(test)]
#[path = "channel_delivery_tests.rs"]
mod tests;
