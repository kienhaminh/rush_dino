//! The system layer that tells the model where an assistant reply is read.

use rushdino_common::models::TELEGRAM_DM_SOURCE;

/// Shared by paired DMs and the platform hint on Telegram channel turns.
pub const TELEGRAM_CHOICE_HINT: &str = "On Telegram, when you need someone to choose, state a preference, \
or review a proposal, suggest concrete options they can act on. Give a short reason for your \
recommendation when useful. Send the question with one clearly labeled choice button per option \
using `channel_send` with `buttons`. Use ordinary text for conversation, explanations and open-ended \
questions that need an answer in the person's own words.";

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
        TELEGRAM_DM_SOURCE => Some(TELEGRAM_CHOICE_HINT),
        _ => None,
    }
}
