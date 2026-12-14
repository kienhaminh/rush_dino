//! The system layer that tells the model where an assistant reply is read.

use rushdino_common::models::TELEGRAM_DM_SOURCE;

macro_rules! chat_hint {
    ($delivery:expr) => {
        concat!(
            include_str!("../../catalog/prompts/chat/reply.md"),
            " ",
            $delivery,
            " ",
            include_str!("../../catalog/prompts/chat/delivery-failure.md")
        )
    };
}

pub const TELEGRAM_DM_HINT: &str =
    chat_hint!(include_str!("../../catalog/prompts/chat/telegram-dm.md"));

pub const WIDE_CHAT_HINT: &str =
    chat_hint!(include_str!("../../catalog/prompts/chat/wide-chat.md"));

/// The hint for a conversation, fixed by its `source` so the cached prompt
/// prefix stays the same turn to turn.
pub fn reply_surface_hint(source: &str) -> Option<&'static str> {
    match source {
        "desktop" | "session" | "desktop_peer" | "group" => Some(WIDE_CHAT_HINT),
        TELEGRAM_DM_SOURCE => Some(TELEGRAM_DM_HINT),
        _ => None,
    }
}
