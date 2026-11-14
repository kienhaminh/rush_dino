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

/// The hint for a conversation, fixed by its `source` so the cached prompt
/// prefix stays the same turn to turn.
pub fn reply_surface_hint(source: &str) -> Option<&'static str> {
    (source == "desktop").then_some(WIDE_CHAT_HINT)
}
