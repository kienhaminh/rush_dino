use chrono::{Local, SecondsFormat, Utc};
use chrono_tz::Tz;
use rushdino_common::models::{Message, Role};
use rushdino_providers::types::ChatRequest;

pub(crate) fn add_current_time(request: &mut ChatRequest) {
    let now = Utc::now();
    let timezone = std::env::var("TZ")
        .ok()
        .or_else(|| iana_time_zone::get_timezone().ok())
        .and_then(|name| name.parse::<Tz>().ok().map(|zone| (name, zone)));
    let (name, local) = match timezone {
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
    let index = request
        .messages
        .iter()
        .rposition(|message| message.role == Role::User && message.is_ephemeral != Some(true))
        .unwrap_or(request.messages.len());
    request.messages.insert(index, message);
}
