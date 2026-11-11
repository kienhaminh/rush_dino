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

pub(crate) fn current_time_message_at(now: chrono::DateTime<Utc>) -> Message {
    let (name, local) = match system_time_zone() {
        Some((name, zone)) => (name, now.with_timezone(&zone).fixed_offset()),
        None => {
            let local = now.with_timezone(&Local).fixed_offset();
            (format!("UTC{}", local.offset()), local)
        }
    };
    let content = format!(
        "[runtime context — ephemeral]\n## Current time\n\
         Local time: {}\nUTC time: {}\nTime zone: {}\n\
         These values come from the machine's clock at this model request. \
         Use this date and time for today, now and relative dates, rather than dates \
         from your training data or earlier conversation. Use the local time zone \
         unless the user specifies another one.",
        local.to_rfc3339_opts(SecondsFormat::Secs, false),
        now.to_rfc3339_opts(SecondsFormat::Secs, true),
        name,
    );
    let mut message = Message::new(uuid::Uuid::new_v4().to_string(), Role::User, content);
    message.is_ephemeral = Some(true);
    message
}

/// Builds the turn's clock message from the latest non-ephemeral user message's `created_at`
/// (the timestamp when the user sent the prompt), falling back to `Utc::now()`.
pub(crate) fn current_time_message_for(messages: &[Message]) -> Message {
    let now = messages
        .iter()
        .rev()
        .find(|message| message.role == Role::User && message.is_ephemeral != Some(true))
        .map(|message| message.created_at)
        .unwrap_or_else(Utc::now);
    current_time_message_at(now)
}

pub(crate) fn insert_time_message(request: &mut ChatRequest, message: Message) {
    let index = request
        .messages
        .iter()
        .rposition(|message| message.role == Role::User && message.is_ephemeral != Some(true))
        .unwrap_or(request.messages.len());
    request.messages.insert(index, message);
}

pub(crate) fn add_current_time(request: &mut ChatRequest) {
    let message = current_time_message_for(&request.messages);
    insert_time_message(request, message);
}
