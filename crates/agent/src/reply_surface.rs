//! The system layer that tells the model where an assistant reply is read.

use rushdino_common::models::TELEGRAM_DM_SOURCE;

/// A paired Telegram DM, where a closing text is posted after whatever the bot already sent.
pub const TELEGRAM_DM_HINT: &str = "The operator reads this reply in their Telegram chat with you. \
If a message you already sent there says it all, answer exactly [NO_REPLY] so nothing more is posted.";

/// The Mac app and the web, which share the Main conversation.
pub const WIDE_CHAT_HINT: &str = "## Where this reply lands\n\
The operator reads this in a wide chat that renders Markdown. Follow the requested format. \
When using Markdown, separate blocks with blank lines and start table rows with `|`.";

/// The hint for a conversation, fixed by its `source` so the cached prompt
/// prefix stays the same turn to turn.
pub fn reply_surface_hint(source: &str) -> Option<&'static str> {
    match source {
        "desktop" => Some(WIDE_CHAT_HINT),
        TELEGRAM_DM_SOURCE => Some(TELEGRAM_DM_HINT),
        _ => None,
    }
}
