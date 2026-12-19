//! What a channel turn is and may do (docs/features/channels.md#channel-turns).
//!
//! A message from an outside chat reaches a bot's inbox from `channel:<id>`, rooted in the
//! channel's own conversation `channel-<id>`. Every turn serving that conversation, Main's or a
//! teammate's on lane `inbox-<bot>@channel-<id>`, is a channel turn.

use std::path::{Path, PathBuf};

use rushdino_common::{chat_prompt, AppError, Result};

use crate::runtime_context::ToolExecutionContext;

/// The inbox sender of a message that came from an outside chat.
pub const CHANNEL_SENDER_PREFIX: &str = "channel:";

/// The prefix of a channel's own conversation.
pub const CHANNEL_CONVERSATION_PREFIX: &str = "channel-";

/// The prefix of the operator's Telegram DM with a bot, `telegram-dm:<bot>:<account>:<chat>`.
const TELEGRAM_DM_PREFIX: &str = "telegram-dm:";

/// What a bot answers when a channel message needs no reply; nothing is posted.
pub const NO_REPLY: &str = "[NO_REPLY]";

pub(crate) const GROUP_PARTICIPATION: &str = concat!("\n\n", chat_prompt!(channel.group));

/// The inbox sender for `channel_id`.
pub fn channel_sender(channel_id: &str) -> String {
    format!("{CHANNEL_SENDER_PREFIX}{channel_id}")
}

/// The channel an inbox sender names, if it is a channel.
pub fn channel_of_sender(sender: &str) -> Option<&str> {
    sender
        .strip_prefix(CHANNEL_SENDER_PREFIX)
        .filter(|id| !id.is_empty())
}

/// The conversation of `channel_id`, which Main's channel turns run on.
pub fn channel_conversation_id(channel_id: &str) -> String {
    format!("{CHANNEL_CONVERSATION_PREFIX}{channel_id}")
}

/// The chat a conversation serves: itself, or the chat a teammate's lane `inbox-<bot>@<chat>`
/// works for.
fn lane_origin(conversation: &str) -> Option<&str> {
    match conversation.strip_prefix("inbox-") {
        Some(lane) => lane.split_once('@').map(|(_, origin)| origin),
        None => Some(conversation),
    }
}

/// The channel a conversation serves: the channel's own conversation, or a teammate's lane for it.
pub fn channel_of_conversation(conversation: &str) -> Option<&str> {
    lane_origin(conversation)?
        .strip_prefix(CHANNEL_CONVERSATION_PREFIX)
        .filter(|id| !id.is_empty())
}

/// Whether `context` answers in Telegram: a channel (group, topic or DM), the operator's
/// Telegram DM, a card picked there, or a teammate's lane for one of them. Telegram shows plain
/// text, so these turns get no widgets.
pub fn serves_telegram(context: &ToolExecutionContext) -> bool {
    context.channel_group
        || context.channel_receipt_id.is_some()
        || context.telegram_card_dm_id.is_some()
        || [
            context
                .root_chat
                .as_ref()
                .map(|root| root.conversation_id.as_str()),
            context.conversation_id.as_deref(),
        ]
        .into_iter()
        .flatten()
        .filter_map(lane_origin)
        .any(|origin| {
            channel_of_conversation(origin).is_some() || origin.starts_with(TELEGRAM_DM_PREFIX)
        })
}

/// Whether `context` serves a Telegram group or topic: a channel turn whose channel is not a DM.
pub async fn serves_channel_group(pool: &sqlx::SqlitePool, context: &ToolExecutionContext) -> bool {
    let Some(channel) = channel_of_context(context) else {
        return false;
    };
    sqlx::query_scalar::<_, i64>(
        "SELECT 1 FROM channels WHERE id=?1 AND platform='telegram' AND kind IN ('group','topic')",
    )
    .bind(&channel)
    .fetch_optional(pool)
    .await
    .unwrap_or_else(|error| {
        tracing::warn!(%channel, %error, "could not read the channel's kind");
        None
    })
    .is_some()
}

/// The channel a turn serves, if it is a channel turn.
pub fn channel_of_context(context: &ToolExecutionContext) -> Option<String> {
    context
        .root_chat
        .as_ref()
        .and_then(|root| channel_of_conversation(&root.conversation_id))
        .or_else(|| {
            context
                .conversation_id
                .as_deref()
                .and_then(channel_of_conversation)
        })
        .map(str::to_owned)
}

/// Resolve an outside-channel bot's own existing workspace, rejecting redirected roots.
/// All arguments, including `is_main`, must come from the trusted runtime context.
pub fn channel_workspace(
    home: &Path,
    actor: &str,
    workspace: Option<&Path>,
    is_main: bool,
) -> Result<PathBuf> {
    if actor.is_empty()
        || actor.trim() != actor
        || actor == "."
        || actor == ".."
        || actor.contains(['/', '\\'])
    {
        return Err(AppError::Validation(
            "channel workspace is unavailable".into(),
        ));
    }
    let runtime = home.canonicalize()?;
    let agent_root = runtime.join("agents").join(actor).join("workspace");
    let main_root = runtime.join(rushdino_common::init::WORK_DIR);
    let expected = match workspace {
        Some(path) => {
            let path = path
                .strip_prefix(home)
                .map(|p| runtime.join(p))
                .unwrap_or_else(|_| path.to_path_buf());
            if path != agent_root && !(is_main && path == main_root) {
                return Err(AppError::Validation(
                    "channel workspace does not belong to this bot".into(),
                ));
            }
            path
        }
        None if is_main => main_root,
        None => {
            return Err(AppError::Validation(
                "channel workspace is unavailable".into(),
            ))
        }
    };
    let canonical = expected
        .canonicalize()
        .map_err(|_| AppError::Validation("channel workspace is unavailable".into()))?;
    if canonical != expected || !canonical.is_dir() {
        return Err(AppError::Validation(
            "channel workspace is unavailable".into(),
        ));
    }
    Ok(canonical)
}

/// Whether an answer means "say nothing".
pub fn is_no_reply(answer: &str) -> bool {
    let trimmed = answer.trim();
    trimmed.is_empty() || trimmed.eq_ignore_ascii_case(NO_REPLY)
}

/// The user turn a bot sees for a channel message: the server-built card, then the text.
pub fn channel_turn_input(card: Option<&str>, text: &str) -> String {
    let card = card
        .map(str::trim)
        .filter(|card| !card.is_empty())
        .unwrap_or("(no channel card)");
    format!(
        chat_prompt!(channel.message),
        card = card,
        text = text,
        NO_REPLY = NO_REPLY
    )
}

#[cfg(test)]
#[path = "channel_turn_tests.rs"]
mod tests;
