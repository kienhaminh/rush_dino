//! The channel card: where a channel turn happens, built from stored records only
//! (docs/features/channels.md#channel-turns).

use super::{
    platform::ChannelPlatform,
    records::{ChannelRow, SeatAccount},
    routing::Attention,
};

pub(super) struct CardInput<'a> {
    pub platform: Option<&'a dyn ChannelPlatform>,
    pub channel: &'a ChannelRow,
    pub seats: &'a [SeatAccount],
    pub bot_id: &'a str,
    pub sender_name: &'a str,
    pub sender_username: Option<&'a str>,
    pub sender_role: &'a str,
    pub attention: Option<Attention>,
    pub telegram_group: Option<TelegramGroupMessage<'a>>,
}

pub(super) struct TelegramGroupMessage<'a> {
    pub message_id: &'a str,
    pub reply_to_message_id: Option<&'a str>,
    pub sender_user_id: &'a str,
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
        Some(name) if !name.is_empty() => format!("@{}", one_line(name)),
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
            one_line(&platform_line(input.platform, &channel.platform))
        ),
        format!(
            "- Channel: \"{}\" ({}), channel id `{}`",
            one_line(&channel.title),
            one_line(kind_label(&channel.kind)),
            one_line(&channel.id)
        ),
    ];
    if let Some(me) = input.seats.iter().find(|seat| seat.bot_id == input.bot_id) {
        lines.push(format!(
            "- You: {} with account {}, seat: {}",
            one_line(&me.bot_name),
            account(me),
            one_line(&me.role)
        ));
    }
    let others: Vec<String> = input
        .seats
        .iter()
        .filter(|seat| seat.bot_id != input.bot_id)
        .map(|seat| {
            format!(
                "{} ({}, {}, bot id: {})",
                one_line(&seat.bot_name),
                account(seat),
                one_line(&seat.role),
                one_line(&seat.bot_id)
            )
        })
        .collect();
    lines.push(format!(
        "- Teammates you already know from the same RushDino team: {}",
        if others.is_empty() {
            "none".to_owned()
        } else {
            others.join("; ")
        }
    ));
    let sender = match input.sender_username.filter(|name| !name.is_empty()) {
        Some(username) => format!("{} (@{})", one_line(input.sender_name), one_line(username)),
        None => one_line(input.sender_name),
    };
    lines.push(format!(
        "- Sender: {sender}, role: {}",
        one_line(role_label(input.sender_role))
    ));
    if let Some(attention) = input.attention {
        let label = match attention {
            Attention::Mention => "direct mention",
            Attention::Reply => "reply to bot",
            Attention::Ambient => "ambient conversation",
            Attention::Peer => "public message from another seated bot",
            Attention::CardPress => "a member pressed a button on your message",
        };
        lines.push(format!("- Attention: {label}"));
    }
    if let Some(message) = &input.telegram_group {
        if input.attention == Some(Attention::CardPress) {
            if let Some(post) = message.reply_to_message_id {
                lines.push(format!("- Card message id: {}", one_line(post)));
            }
        } else {
            lines.push(format!(
                "- Current message id: {}",
                one_line(message.message_id)
            ));
            if let Some(reply_to) = message.reply_to_message_id {
                lines.push(format!("- Reply to message id: {}", one_line(reply_to)));
            }
        }
        let id_label = if input.sender_role == "bot" {
            "Sender bot id"
        } else {
            "Sender user id"
        };
        lines.push(format!(
            "- {id_label}: {}",
            one_line(message.sender_user_id)
        ));
    }
    let notes = one_line(&channel.notes);
    if !notes.is_empty() {
        lines.push(format!("- Operator's notes for this channel: {notes}"));
    }
    lines.join("\n")
}
