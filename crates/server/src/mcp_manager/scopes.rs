//! How far the operator's yes to a connector action reaches. When the action reviewer is unsure
//! about a call, the operator is asked, and the card offers three yeses: this call only, this
//! tool for the bot in this chat (kept in memory until the server restarts), or this tool for the
//! bot always (a `connector` grant in `sandbox_grants`, removed under Settings › Sandbox). A yes
//! that reaches further only replaces the question: the reviewer still checks every call, and a
//! call it turns down stays turned down.
//!
//! Actions that delete, send or share something, pay, or change passwords and permissions are
//! asked every time, whatever was allowed before; their card offers only "Allow once".
use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
};

use sqlx::SqlitePool;

use rushdino_common::sandbox_grants::{self, GrantKind, GrantedBy};

/// Answer values beyond the card's plain "allow".
pub(super) const IN_THIS_CHAT: &str = "chat";
pub(super) const ALWAYS: &str = "always";

/// Words in a connector tool's name that mark an action the operator is asked about every time.
const ALWAYS_ASK_WORDS: &[&str] = &[
    // Gone for good.
    "delete",
    "remove",
    "trash",
    "destroy",
    "purge",
    "erase",
    "drop",
    "wipe",
    // Reaches other people.
    "send",
    "forward",
    "reply",
    "post",
    "publish",
    "share",
    "invite",
    "notify",
    "broadcast",
    // Money.
    "pay",
    "payment",
    "purchase",
    "buy",
    "charge",
    "refund",
    "transfer",
    "checkout",
    // Who can get in.
    "password",
    "permission",
    "permissions",
    "security",
    "grant",
    "revoke",
    "role",
    "roles",
];

/// Whether the operator is asked about every call of connector tool `tool` (its name as the
/// server reports it), so no earlier yes covers it.
pub(super) fn always_asks(tool: &str) -> bool {
    words(tool)
        .iter()
        .any(|word| ALWAYS_ASK_WORDS.contains(&word.as_str()))
}

/// `sendMessage`, `send_message`, `send-message` and `Send Message` are all `send`, `message`.
fn words(name: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut previous_lower = false;
    for ch in name.chars() {
        if !ch.is_alphanumeric() {
            previous_lower = false;
            if !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
            continue;
        }
        if ch.is_uppercase() && previous_lower && !current.is_empty() {
            words.push(std::mem::take(&mut current));
        }
        previous_lower = ch.is_lowercase() || ch.is_ascii_digit();
        current.extend(ch.to_lowercase());
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

/// One bot's yes for one tool in one chat.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ChatYes {
    bot: String,
    chat: String,
    tool: String,
}

/// The yeses that outlast one call.
#[derive(Clone, Default)]
pub(crate) struct ApprovalScopes {
    pool: Option<Arc<SqlitePool>>,
    chats: Arc<Mutex<HashSet<ChatYes>>>,
}

impl ApprovalScopes {
    pub(crate) fn new(pool: Option<Arc<SqlitePool>>) -> Self {
        Self {
            pool,
            chats: Arc::default(),
        }
    }

    /// Whether `bot` may run `tool` (`<server>__<tool>`) in `chat` without asking again.
    pub(super) async fn allows(&self, bot: &str, chat: Option<&str>, tool: &str) -> bool {
        if let Some(chat) = chat {
            let key = ChatYes {
                bot: bot.to_owned(),
                chat: chat.to_owned(),
                tool: tool.to_owned(),
            };
            if self
                .chats
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains(&key)
            {
                return true;
            }
        }
        let Some(pool) = self.pool.as_deref() else {
            return false;
        };
        match sandbox_grants::has(pool, bot, GrantKind::Connector, tool).await {
            Ok(true) => {
                if let Err(error) =
                    sandbox_grants::touch(pool, bot, GrantKind::Connector, tool).await
                {
                    tracing::warn!(%error, bot, tool, "could not note a connector grant's use");
                }
                true
            }
            Ok(false) => false,
            Err(error) => {
                tracing::warn!(%error, bot, tool, "could not read connector grants; asking");
                false
            }
        }
    }

    /// Keeps the operator's `answer` when it reaches past this call. `false` when it could not be
    /// kept (no chat to keep it for, or no database); the call itself is still allowed.
    pub(super) async fn remember(
        &self,
        answer: &str,
        bot: &str,
        chat: Option<&str>,
        tool: &str,
    ) -> bool {
        match answer {
            IN_THIS_CHAT => {
                let Some(chat) = chat else {
                    return false;
                };
                self.chats
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(ChatYes {
                        bot: bot.to_owned(),
                        chat: chat.to_owned(),
                        tool: tool.to_owned(),
                    });
                true
            }
            ALWAYS => {
                let Some(pool) = self.pool.as_deref() else {
                    return false;
                };
                match sandbox_grants::grant(
                    pool,
                    bot,
                    GrantKind::Connector,
                    tool,
                    GrantedBy::Operator,
                    "",
                )
                .await
                {
                    Ok(_) => true,
                    Err(error) => {
                        tracing::warn!(%error, bot, tool, "could not keep a connector grant");
                        false
                    }
                }
            }
            _ => false,
        }
    }
}

#[cfg(test)]
#[path = "scopes_tests.rs"]
mod tests;
