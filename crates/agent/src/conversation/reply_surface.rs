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

pub const GROUP_CHAT_HINT: &str = concat!(
    chat_prompt!(core.reply),
    " ",
    chat_prompt!(core.delivery_failure)
);

/// Hint for Space file chats and pinned Space folder turns: keeps reply and failure
/// guidance without referencing the legacy `~/.rushdino/space/` server folder.
pub const SPACE_CHAT_HINT: &str = GROUP_CHAT_HINT;

/// The hint for a conversation, fixed by its `source` so the cached prompt
/// prefix stays the same turn to turn.
pub fn reply_surface_hint(source: &str) -> Option<&'static str> {
    match source {
        "desktop" | "session" | "desktop_peer" => Some(WIDE_CHAT_HINT),
        "group" => Some(GROUP_CHAT_HINT),
        TELEGRAM_DM_SOURCE => Some(TELEGRAM_DM_HINT),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_surface_uses_group_hint_without_desktop_delivery_guidance() {
        assert_eq!(reply_surface_hint("group"), Some(GROUP_CHAT_HINT));
        assert_eq!(reply_surface_hint("desktop"), Some(WIDE_CHAT_HINT));
        assert_eq!(reply_surface_hint("session"), Some(WIDE_CHAT_HINT));
        assert_eq!(reply_surface_hint("desktop_peer"), Some(WIDE_CHAT_HINT));
        assert_eq!(
            reply_surface_hint(TELEGRAM_DM_SOURCE),
            Some(TELEGRAM_DM_HINT)
        );
        assert!(!GROUP_CHAT_HINT.contains("~/.rushdino/space/"));
        assert!(WIDE_CHAT_HINT.contains("~/.rushdino/space/"));
    }
}
