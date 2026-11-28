use chrono::{DateTime, Utc};
use uuid::Uuid;

use rushdino_common::{AppError, Result};

pub(super) const PAIRING_TTL_MINUTES: i64 = 10;
const PAIRING_ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

pub(super) fn is_unexpired(expires_at: &str) -> bool {
    DateTime::parse_from_rfc3339(expires_at)
        .map(|dt| dt.with_timezone(&Utc) > Utc::now())
        .unwrap_or(false)
}

pub(crate) fn validate_token_format(raw: &str) -> Result<String> {
    let token = raw.trim();
    if token.len() < 10
        || token.len() > 256
        || !token.contains(':')
        || !token.chars().all(|c| c.is_ascii_graphic())
    {
        return Err(AppError::Validation(
            "Enter a valid Telegram bot token from @BotFather.".into(),
        ));
    }
    Ok(token.to_owned())
}

pub(crate) fn generate_pairing_code() -> String {
    let uuid = Uuid::new_v4();
    let bytes = uuid.as_bytes();
    let mut out = String::with_capacity(6);
    for idx in 0..6 {
        let ch = PAIRING_ALPHABET[(bytes[idx] & 0x1F) as usize] as char;
        out.push(ch);
    }
    out
}

pub(crate) fn constant_time_eq_ci(provided: &str, expected: &str) -> bool {
    let a = provided.trim().to_ascii_uppercase();
    let b = expected.trim().to_ascii_uppercase();
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.bytes().zip(b.bytes()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub(crate) fn parse_pairing_code(text: &str) -> Option<&str> {
    let mut parts = text.split_whitespace();
    let command = parts.next()?;
    let cmd_base = command.split('@').next().unwrap_or(command);
    if !matches!(cmd_base, "/pair" | "/start") {
        return None;
    }
    let code = parts.next()?.trim();
    if code.is_empty() || parts.next().is_some() {
        return None;
    }
    Some(code)
}

pub(super) fn is_bare_start_command(text: &str) -> bool {
    let mut parts = text.split_whitespace();
    let Some(command) = parts.next() else {
        return false;
    };
    let cmd_base = command.split('@').next().unwrap_or(command);
    cmd_base == "/start" && parts.next().is_none()
}
