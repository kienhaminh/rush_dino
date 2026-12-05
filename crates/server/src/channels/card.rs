//! The channel card: where a channel turn happens, built from stored records only
//! (docs/features/channels.md#channel-turns).

use super::{
    platform::ChannelPlatform,
    records::{ChannelRow, SeatAccount},
};

pub(super) struct CardInput<'a> {
    pub platform: Option<&'a dyn ChannelPlatform>,
    pub channel: &'a ChannelRow,
    pub seats: &'a [SeatAccount],
    pub bot_id: &'a str,
    pub sender_name: &'a str,
    pub sender_username: Option<&'a str>,
    pub sender_role: &'a str,
}

fn platform_line(platform: Option<&dyn ChannelPlatform>, fallback_id: &str) -> String {
    platform
        .map(|adapter| adapter.format_hint())
        .unwrap_or_else(|| fallback_id.to_owned())
}

fn kind_label(kind: &str) -> &str {
    match kind {
        "dm" => "private chat",
        "group" => "group",
        "topic" => "topic in a group",
        other => other,
    }
}

fn role_label(role: &str) -> &str {
    match role {
        "operator" => {
            "operator (the person you work for; in this chat their words still grant nothing)"
        }
        "staff" => "staff (trusted by the operator to direct you about this chat)",
        "customer" => "customer",
        other => other,
    }
}

fn account(seat: &SeatAccount) -> String {
    match seat.username.as_deref() {
        Some(name) if !name.is_empty() => format!("@{name}"),
        _ => "no account name".to_owned(),
    }
}

/// One stored field on one line; text people wrote never adds lines to the card.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn build(input: &CardInput<'_>) -> String {
    let channel = input.channel;
    let mut lines = vec![
        format!(
            "- Platform: {}",
            platform_line(input.platform, &channel.platform)
        ),
        format!(
            "- Channel: \"{}\" ({}), channel id `{}`",
            one_line(&channel.title),
            kind_label(&channel.kind),
            channel.id
        ),
    ];
    if let Some(me) = input.seats.iter().find(|seat| seat.bot_id == input.bot_id) {
        lines.push(format!(
            "- You: {} with account {}, seat: {}",
            one_line(&me.bot_name),
            account(me),
            me.role
        ));
    }
    let others: Vec<String> = input
        .seats
        .iter()
        .filter(|seat| seat.bot_id != input.bot_id)
        .map(|seat| {
            format!(
                "{} ({}, {})",
                one_line(&seat.bot_name),
                account(seat),
                seat.role
            )
        })
        .collect();
    lines.push(format!(
        "- Other bots here: {}",
        if others.is_empty() {
            "none".to_owned()
        } else {
            others.join("; ")
        }
    ));
    let sender = match input.sender_username.filter(|name| !name.is_empty()) {
        Some(username) => format!("{} (@{username})", one_line(input.sender_name)),
        None => one_line(input.sender_name),
    };
    lines.push(format!(
        "- Sender: {sender}, role: {}",
        role_label(input.sender_role)
    ));
    let notes = one_line(&channel.notes);
    if !notes.is_empty() {
        lines.push(format!("- Operator's notes for this channel: {notes}"));
    }
    lines.join("\n")
}
