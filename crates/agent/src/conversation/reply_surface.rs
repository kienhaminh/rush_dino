//! The system layer that tells the model where an assistant reply is read.

use rushdino_common::{chat_prompt, models::TELEGRAM_DM_SOURCE};

pub const TELEGRAM_DM_HINT: &str = chat_prompt!(telegram.direct);
pub const WIDE_CHAT_HINT: &str = chat_prompt!(desktop.delivery);

/// The hint for a conversation, fixed by its `source` so the cached prompt
/// prefix stays the same turn to turn.
pub fn reply_surface_hint(source: &str) -> Option<&'static str> {
    match source {
        "desktop" | "session" | "desktop_peer" => Some(WIDE_CHAT_HINT),
        TELEGRAM_DM_SOURCE => Some(TELEGRAM_DM_HINT),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_messages_supply_their_own_delivery_guidance() {
        assert_eq!(reply_surface_hint("group"), None);
        assert_eq!(reply_surface_hint("desktop"), Some(WIDE_CHAT_HINT));
        assert_eq!(reply_surface_hint("session"), Some(WIDE_CHAT_HINT));
        assert_eq!(reply_surface_hint("desktop_peer"), Some(WIDE_CHAT_HINT));
        assert_eq!(
            reply_surface_hint(TELEGRAM_DM_SOURCE),
            Some(TELEGRAM_DM_HINT)
        );

        assert!(WIDE_CHAT_HINT.contains("~/.rushdino/space/"));
    }
}
