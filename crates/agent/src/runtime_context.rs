use chrono::{Local, SecondsFormat, Utc};
use chrono_tz::Tz;
use rushdino_common::models::{Message, Role};
use rushdino_providers::types::ChatRequest;

/// The machine's IANA time zone: `TZ` when it names one, otherwise the OS setting.
pub(crate) fn system_time_zone() -> Option<(String, Tz)> {
    let named = |name: String| name.parse::<Tz>().ok().map(|zone| (name, zone));
    std::env::var("TZ")
        .ok()
        .and_then(named)
        .or_else(|| iana_time_zone::get_timezone().ok().and_then(named))
}

/// Deterministic timestamp header derived from a user message's persisted `created_at` so
/// cross-turn model prefixes stay byte-identical without mutating stored display text.
pub(crate) fn format_user_turn_time(now: chrono::DateTime<Utc>) -> String {
    let (name, local) = match system_time_zone() {
        Some((name, zone)) => (name, now.with_timezone(&zone).fixed_offset()),
        None => {
            let local = now.with_timezone(&Local).fixed_offset();
            (format!("UTC{}", local.offset()), local)
        }
    };
    format!(
        "[sent {} | {}]\n",
        local.to_rfc3339_opts(SecondsFormat::Secs, false),
        name,
    )
}

/// Stamps every persisted (non-ephemeral) user message in `request` with `[sent ...]` if not
/// already stamped, leaving stored SQLite history clean while keeping prompt prefixes stable
/// across turns.
pub(crate) fn stamp_user_message_times(request: &mut ChatRequest) {
    for msg in &mut request.messages {
        if msg.role == Role::User
            && msg.is_ephemeral != Some(true)
            && !msg.content.starts_with("[sent ")
        {
            let prefix = format_user_turn_time(msg.created_at);
            msg.content = format!("{prefix}{}", msg.content);
        }
    }
}

pub(crate) fn insert_ephemeral_before_last_user(request: &mut ChatRequest, message: Message) {
    let index = request
        .messages
        .iter()
        .rposition(|message| message.role == Role::User && message.is_ephemeral != Some(true))
        .unwrap_or(request.messages.len());
    request.messages.insert(index, message);
}
