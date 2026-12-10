//! Let a speaking bot react to the human message that triggered its Telegram turn.

use std::sync::Arc;

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use sqlx::SqlitePool;

use rushdino_agent::{
    caller::Turn, channel_turn::channel_of_context, ToolCategory, ToolContext, ToolMetadata,
    TypedTool,
};
use rushdino_common::{error::RefusalKind, AppError, Result};

use crate::channels::ChannelPlatformSlot;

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

fn unavailable() -> AppError {
    AppError::Refused {
        kind: RefusalKind::Forbidden,
        code: "channel_reaction_not_available",
        message: "a reaction needs a current turn from a person in an active Telegram group or topic where you can speak".into(),
    }
}

/// Telegram's ReactionTypeEmoji values omit optional emoji presentation selectors.
fn standard_emoji(raw: &str) -> Result<String> {
    const STANDARD: &str = "❤ 👍 👎 🔥 🥰 👏 😁 🤔 🤯 😱 🤬 😢 🎉 🤩 🤮 💩 🙏 👌 🕊 🤡 🥱 🥴 😍 🐳 ❤‍🔥 🌚 🌭 💯 🤣 ⚡ 🍌 🏆 💔 🤨 😐 🍓 🍾 💋 🖕 😈 😴 😭 🤓 👻 👨‍💻 👀 🎃 🙈 😇 😨 🤝 ✍ 🤗 🫡 🎅 🎄 ☃ 💅 🤪 🗿 🆒 💘 🙉 🦄 😘 💊 🙊 😎 👾 🤷‍♂ 🤷 🤷‍♀ 😡";
    let emoji = raw.replace('\u{fe0f}', "");
    if STANDARD
        .split_ascii_whitespace()
        .any(|valid| valid == emoji)
    {
        Ok(emoji)
    } else {
        Err(AppError::Validation(
            "choose one standard Telegram reaction emoji".into(),
        ))
    }
}

async fn reaction_target(pool: &SqlitePool, ctx: &ToolContext) -> Result<(String, String)> {
    if ctx.turn == Turn::Background {
        return Err(unavailable());
    }
    let channel = channel_of_context(ctx).ok_or_else(unavailable)?;
    let receipt = ctx.channel_receipt_id.as_deref().ok_or_else(unavailable)?;
    // The public dialogue view excludes held messages, blocked senders and inactive channels.
    // The receipt fixes the actor and the exact message even when several topics are active.
    sqlx::query_as(
        "SELECT c.external_chat_id, d.platform_message_id
         FROM channel_message_turns t
         JOIN channel_messages m ON m.id=t.inbound_id
         JOIN telegram_group_dialogue d ON d.position=m.rowid AND d.direction='in'
         JOIN channels c ON c.id=d.channel_id
         JOIN channel_seats s ON s.channel_id=c.id AND s.bot_id=t.bot_id
         JOIN bots b ON b.id=s.bot_id
         JOIN bot_telegram_connections conn ON conn.agent_id=b.id AND conn.enabled=1
         JOIN agent_messages a ON a.id=t.agent_message_id AND a.to_agent=b.id
         WHERE t.agent_message_id=? AND t.bot_id=? AND c.id=? AND d.message_number>0
           AND s.role IN ('lead','member') AND (b.id='main' OR b.inbox_enabled=1)
           AND a.from_agent='channel:' || c.id AND a.kind='request'
           AND a.state='processing' AND a.loop_id IS NULL",
    )
    .bind(receipt)
    .bind(&ctx.actor_id)
    .bind(channel)
    .fetch_optional(pool)
    .await?
    .ok_or_else(unavailable)
}

#[async_trait]
impl TypedTool for ChannelReactTool {
    type Args = ChannelReactArgs;
    type Output = String;

    fn name(&self) -> &str {
        "channel_react"
    }

    fn action_scope(&self, _args: &serde_json::Value) -> rushdino_agent::ActionScope {
        rushdino_agent::ActionScope::Conversation
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::server_core("channel_react", ToolCategory::Messaging)
            .with_max_calls_per_turn(1)
    }

    fn description(&self) -> &str {
        "Set your own native Telegram reaction on the current human message in this group or topic. Choose one emoji that fits the conversation. The group controls which reactions it accepts. If the reaction is your whole response, finish with [NO_REPLY]."
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<String> {
        let (chat, message) = reaction_target(&self.pool, ctx).await?;
        let emoji = standard_emoji(&args.emoji)?;
        let telegram = self
            .platforms
            .get()
            .and_then(|p| p.get("telegram"))
            .ok_or_else(|| AppError::Agent("Telegram is unavailable".into()))?;
        telegram
            .set_message_reaction(&ctx.actor_id, &chat, &message, &emoji)
            .await
            .map_err(|err| AppError::Agent(format!("Telegram reaction failed: {err}")))?;
        Ok(format!("Reacted {emoji} to the current message."))
    }
}

#[cfg(test)]
#[path = "channel_react_tests.rs"]
mod tests;
