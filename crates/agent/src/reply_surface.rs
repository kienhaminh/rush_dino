//! The system layer that tells the model where an assistant reply is read.

use rushdino_common::models::TELEGRAM_DM_SOURCE;

/// A paired Telegram DM, where a closing text is posted after whatever the bot already sent.
pub const TELEGRAM_DM_HINT: &str = "The operator reads this reply in their Telegram chat with you. \
If a message you already sent there says it all, answer exactly [NO_REPLY] so nothing more is posted.";

/// The Mac app and the web, which share the Main conversation.
pub const WIDE_CHAT_HINT: &str = "## Where this reply lands\n\
The operator reads this reply in the RushDino Mac app or web: a wide chat that renders markdown. \
Put the key numbers, charts and sources inline with the answer, and do not wrap it in extra boxes, \
cards or panels. Keep a short answer to plain sentences. Lay out a longer one as markdown: a `##` or \
`###` heading on its own line for each section, a blank line between paragraphs, lists, tables and \
code blocks, a table whose header row starts with `|` on its own line and that ends with a blank \
line before the text after it, and the explanation of a numbered item indented under it so the \
numbering carries on.";

/// The hint for a conversation, fixed by its `source` so the cached prompt
/// prefix stays the same turn to turn.
pub fn reply_surface_hint(source: &str) -> Option<&'static str> {
    match source {
        "desktop" => Some(WIDE_CHAT_HINT),
        TELEGRAM_DM_SOURCE => Some(TELEGRAM_DM_HINT),
        _ => None,
    }
}
