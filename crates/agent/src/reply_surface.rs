//! The system layer that tells the model where an assistant reply is read.

/// The Mac app and the web, which share the Main conversation.
pub const WIDE_CHAT_HINT: &str = "## Where this reply lands\n\
The operator reads this reply in the RushDino Mac app or web: a wide chat that renders markdown. \
Use `send_user` to communicate with the operator proactively (including progress updates and the final answer), \
then return no tool calls to finish the turn. \
Put the key numbers, charts and sources inline with the answer, and do not wrap it in extra boxes, \
cards or panels. Keep a short answer to plain sentences. Lay out a longer one as markdown: a `##` or \
`###` heading on its own line for each section, a blank line between paragraphs, lists, tables and \
code blocks, a table whose header row starts with `|` on its own line and that ends with a blank \
line before the text after it, and the explanation of a numbered item indented under it so the \
numbering carries on.";

/// A direct Telegram chat, delivered as plain text.
pub const TELEGRAM_CHAT_HINT: &str = "## Where this reply lands\n\
The operator reads this reply in a direct Telegram chat, delivered as plain text on a phone. \
Answer in a few plain sentences and keep status updates short. Use `send_user` (or `send_message`) \
for a meaningful milestone, blocker, or answer, then return no tool calls to finish the turn; skip trivial preambles and \
heartbeats, and do not repeat an update as the final answer. Linked asynchronous Task, Workflow and Project outcomes \
are delivered automatically. Do not promise a scheduled notification without a Task or Workflow. \
Do not use markdown tables, headings or panels. Leave long details in the RushDino app and say \
where to find them.";

/// The hint for a conversation, fixed by its `source` so the cached prompt
/// prefix stays the same turn to turn. Telegram groups have their own system
/// prompt and get none.
pub fn reply_surface_hint(source: &str, telegram_group: bool) -> Option<&'static str> {
    match source {
        "desktop" => Some(WIDE_CHAT_HINT),
        "telegram" if !telegram_group => Some(TELEGRAM_CHAT_HINT),
        _ => None,
    }
}
