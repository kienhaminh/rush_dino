//! The system layer that tells the model where an assistant reply is read.

use rushdino_common::{chat_prompt, models::TELEGRAM_DM_SOURCE};

macro_rules! chat_hint {
    ($delivery:expr) => {
        concat!(
            chat_prompt!(core.reply),
            " ",
            $delivery,
            " ",
            chat_prompt!(core.delivery_failure)
        )
    };
}

pub const TELEGRAM_DM_HINT: &str = chat_hint!(chat_prompt!(telegram.direct));

pub const WIDE_CHAT_HINT: &str = chat_hint!(chat_prompt!(desktop.delivery));

/// The hint for a conversation, fixed by its `source` so the cached prompt
/// prefix stays the same turn to turn.
pub fn reply_surface_hint(source: &str) -> Option<&'static str> {
    match source {
        "desktop" | "session" | "desktop_peer" | "group" => Some(WIDE_CHAT_HINT),
        TELEGRAM_DM_SOURCE => Some(TELEGRAM_DM_HINT),
        _ => None,
    }
}
