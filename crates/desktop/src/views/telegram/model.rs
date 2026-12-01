//! Rules of the Telegram dialog (web `BotTelegramDialog`), kept apart from rendering.

use serde::Deserialize;
use serde_json::{Value, json};

/// `GET/PUT/DELETE /api/agents/:id/telegram` and `POST …/telegram/pair` response.
#[derive(Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TelegramConnection {
    pub state: String,
    pub bot_username: Option<String>,
    pub paired: bool,
    pub allowed_chat_id: Option<i64>,
    pub allowed_username: Option<String>,
    /// One-time code; only shown in the dialog, never logged.
    pub pairing_code: Option<String>,
    pub last_error: Option<String>,
    pub token_configured: bool,
}

impl std::fmt::Debug for TelegramConnection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TelegramConnection")
            .field("state", &self.state)
            .field("bot_username", &self.bot_username)
            .field("paired", &self.paired)
            .field("pairing_code", &self.pairing_code.as_ref().map(|_| "***"))
            .field("token_configured", &self.token_configured)
            .finish_non_exhaustive()
    }
}

pub const TOKEN_REQUIRED: &str = "Enter a Telegram bot token from @BotFather.";

pub fn validate_token(raw: &str) -> Result<String, &'static str> {
    let token = raw.trim();
    if token.is_empty() {
        Err(TOKEN_REQUIRED)
    } else {
        Ok(token.to_owned())
    }
}

pub fn connect_body(token: &str) -> Value {
    json!({ "botToken": token })
}

pub const SERVER_NOT_READY: &str = "The local server is not ready yet. Try again in a moment.";

/// The dialog may close (×, Escape, backdrop, Enter) only while no request is running.
pub fn may_close(busy: bool) -> bool {
    !busy
}

/// Enter connects with the typed token only while the form is shown (status known) and no
/// request runs; it never closes the dialog.
pub fn enter_submits(form_shown: bool, busy: bool) -> bool {
    form_shown && !busy
}

/// A status read applies only if no action started after it was sent.
pub fn read_is_current(sent_at: u64, now: u64) -> bool {
    sent_at == now
}

pub fn pair_command(status: &TelegramConnection) -> Option<String> {
    status
        .pairing_code
        .as_deref()
        .filter(|code| !code.trim().is_empty())
        .map(|code| format!("/pair {code}"))
}

pub fn paired_line(status: &TelegramConnection) -> String {
    if let Some(user) = status.allowed_username.as_deref().filter(|u| !u.is_empty()) {
        format!("Paired with @{user}")
    } else if let Some(chat) = status.allowed_chat_id {
        format!("Chat ID {chat}")
    } else {
        "Private DM paired".to_owned()
    }
}

pub fn submit_label(token_configured: bool, pending: bool) -> &'static str {
    match (pending, token_configured) {
        (true, _) => "Connecting…",
        (false, true) => "Save token",
        (false, false) => "Connect",
    }
}

pub fn pair_label(paired: bool, pending: bool) -> &'static str {
    match (pending, paired) {
        (true, _) => "Generating…",
        (false, true) => "Pair another chat",
        (false, false) => "New code",
    }
}

/// `https://t.me/<username>` only for a well-formed Telegram username, so a value from
/// the server can never point the operator's browser anywhere else.
pub fn bot_link(username: &str) -> Option<String> {
    let valid = (1..=64).contains(&username.len())
        && username.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    valid.then(|| format!("https://t.me/{username}"))
}
