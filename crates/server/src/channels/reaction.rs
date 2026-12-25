//! A speaking bot reacts to the human message that started its Telegram group or topic turn
//! (docs/features/channels.md). `channel_send` (`react_emoji`) adapts it.

use sqlx::SqlitePool;

use rushdino_agent::{
    caller::TurnAuthority, channel_receipt::live_receipt, channel_turn::channel_of_context,
    ToolContext,
};
use rushdino_common::{error::RefusalKind, AppError, Result};

use super::ChannelPlatformSlot;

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

/// The chat and message a reaction goes on: the visible human message of this turn's live receipt.
async fn reaction_target(pool: &SqlitePool, ctx: &ToolContext) -> Result<(String, String)> {
    if ctx.turn == TurnAuthority::Background {
        return Err(unavailable());
    }
    let channel = channel_of_context(ctx).ok_or_else(unavailable)?;
    let receipt = ctx.channel_receipt_id.as_deref().ok_or_else(unavailable)?;
    let mut conn = pool.acquire().await?;
    let live = live_receipt(&mut conn, receipt, &ctx.actor_id, &channel)
        .await?
        .ok_or_else(unavailable)?;
    let message = live.person_message_id.ok_or_else(unavailable)?;
    Ok((live.external_chat_id, message))
}

/// Sets the calling bot's own reaction on the message that started its turn; returns the emoji
/// as sent.
pub(crate) async fn react_to_turn_message(
    pool: &SqlitePool,
    platforms: &ChannelPlatformSlot,
    ctx: &ToolContext,
    emoji: &str,
) -> Result<String> {
    let (chat, message) = reaction_target(pool, ctx).await?;
    let emoji = standard_emoji(emoji)?;
    let telegram = platforms
        .get()
        .and_then(|p| p.get("telegram"))
        .ok_or_else(|| AppError::Agent("Telegram is unavailable".into()))?;
    telegram
        .set_message_reaction(&ctx.actor_id, &chat, &message, &emoji)
        .await
        .map_err(|err| AppError::Agent(format!("Telegram reaction failed: {err}")))?;
    Ok(emoji)
}

#[cfg(test)]
#[path = "reaction_tests.rs"]
mod tests;
