//! The system layer that tells the model where an assistant reply is read.

use rushdino_common::models::TELEGRAM_DM_SOURCE;

macro_rules! chat_hint {
    ($delivery:literal) => {
        concat!(
            "Honor requested formats and inline detail. Otherwise reply naturally in 1–3 short sentences. \
             Lead with the outcome, essential links or blockers. Skip routine recaps. \
             Put substantial detail in a document automatically unless already delivered. ",
            $delivery,
            " If delivery fails, briefly explain and give the essentials here."
        )
    };
}

pub const TELEGRAM_DM_HINT: &str = chat_hint!(
    "In this Telegram DM, attach documents with a short caption. \
     If already answered, reply exactly [NO_REPLY] to suppress another post."
);

pub const WIDE_CHAT_HINT: &str = chat_hint!(
    "When writing is allowed, use the space tool for new artifacts in My Space (default ~/.rushdino/space/). Publish documents as Markdown Results. For existing desktop files outside Space, use read, edit or write with the client target and the exact absolute or ~/ path supplied. Ask if the path is missing. Keep originals in place unless asked to copy them. Separate Markdown blocks with blank lines and start table rows with `|`."
);

/// The hint for a conversation, fixed by its `source` so the cached prompt
/// prefix stays the same turn to turn.
pub fn reply_surface_hint(source: &str) -> Option<&'static str> {
    match source {
        "desktop" | "session" | "desktop_peer" | "group" => Some(WIDE_CHAT_HINT),
        TELEGRAM_DM_SOURCE => Some(TELEGRAM_DM_HINT),
        _ => None,
    }
}
