//! The channel gateway: outside chats, the bots seated in them, routing, the channel card and
//! the outbox (docs/features/channels.md).

pub(crate) mod attachment;
mod channel_header;
pub(crate) mod history;
mod managed;
pub(crate) mod media;
mod membership;
mod memory;
mod outbox;
mod peer_discussion;
pub(crate) mod platform;
pub(crate) mod posting;
pub(crate) mod profile;
pub(crate) use profile::ProfileChange;
pub(crate) mod reaction;
mod records;
mod reply_gate;
mod review;
mod routing;
mod task_delivery;
pub(crate) use task_delivery::deliver_task;
pub(crate) mod telegram;

use std::sync::{Arc, OnceLock};

use rushdino_agent::ChannelTurnInput;
use rushdino_common::Result;

use crate::runtime_state::RuntimeState;

pub(crate) use managed::{
    ensure_roles_caller, list_channels_for_operator, people_for_operator, set_person_for_operator,
    set_seat_for_operator,
};
pub(crate) use membership::remove_group_seats;
pub(crate) use memory::{
    change_memory, channel_memory, read_memory, ChannelMemoryView, MemoryChange, MemoryKind,
};
pub(crate) use outbox::run_outbox_worker;
pub(crate) use platform::{ChannelPlatform, ChannelPlatformRegistry, DeliveryError};
pub(crate) use records::{
    get_channel, list_channel_messages, list_channels, update_channel, ChannelMessageView,
    ChannelUpdate, ChannelView,
};
pub(crate) use review::{
    channel_operator_ids, channel_people, channel_work, platform_operator_ids, ChannelPersonView,
    ChannelWorkItem, PendingQuestion,
};

/// The platform registry, filled once the app state exists; engine-built tools read it at call
/// time because the first engine is built before it.
pub(crate) type ChannelPlatformSlot = Arc<OnceLock<Arc<ChannelPlatformRegistry>>>;

/// The kind of an outside chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelKind {
    Dm,
    Group,
    Topic,
}

impl ChannelKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dm => "dm",
            Self::Group => "group",
            Self::Topic => "topic",
        }
    }
}

/// One message a bot's account received from an outside chat, in the platform-neutral shape.
#[derive(Debug, Clone)]
pub struct InboundMessage {
    pub platform: &'static str,
    /// The bot whose account received it.
    pub bot_id: String,
    pub chat_id: String,
    /// The topic inside the chat, or empty.
    pub thread_id: String,
    pub kind: ChannelKind,
    pub title: String,
    pub message_id: String,
    pub sender_user_id: String,
    pub sender_name: String,
    pub sender_username: Option<String>,
    /// Whether the sender is the operator's paired platform user.
    pub sender_is_operator: bool,
    /// A forward, attachment or callback cannot grant access to private resources.
    pub indirect: bool,
    pub text: String,
    /// The account usernames the text mentions, lowercased and without `@`.
    pub mentions: Vec<String>,
    /// The account username of the bot whose message this one replies to, lowercased.
    pub reply_to_username: Option<String>,
    pub reply_to_message_id: Option<String>,
}

/// What happened to an inbound message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IngestOutcome {
    /// This delivery has already been handled.
    Duplicate,
    /// Archived through a listening seat; another account may receive its own copy.
    Observed,
    /// Kept, but no turn runs: the channel is not active, the sender is blocked, or no seat answers.
    Held(String),
    /// Archived for group dialogue context, but skipped for this bot by Jev's reply gate.
    Skipped { bot_id: String },
    /// Queued for this bot.
    Routed {
        bot_id: String,
        agent_message_id: String,
    },
}

/// Archives a message once and admits the speaking seat selected for this delivery.
pub async fn ingest(
    runtime: &RuntimeState,
    channel_platforms: &ChannelPlatformRegistry,
    inbound: InboundMessage,
) -> Result<IngestOutcome> {
    ingest_inner(runtime, channel_platforms, inbound, None, None).await
}

/// Admit a card click only through its existing channel and the sending bot’s current seat.
pub(crate) async fn ingest_card_click(
    runtime: &RuntimeState,
    channel_platforms: &ChannelPlatformRegistry,
    inbound: InboundMessage,
    channel_id: &str,
) -> Result<IngestOutcome> {
    ingest_inner(runtime, channel_platforms, inbound, Some(channel_id), None).await
}

async fn ingest_inner(
    runtime: &RuntimeState,
    channel_platforms: &ChannelPlatformRegistry,
    inbound: InboundMessage,
    card_channel_id: Option<&str>,
    jev_override: Option<&rushdino_agent::jev::JevClient>,
) -> Result<IngestOutcome> {
    let pool = runtime.pool();
    let pool = pool.as_ref();
    let channel = if let Some(id) = card_channel_id {
        let Some(channel) = records::existing_card_channel(pool, id, &inbound).await? else {
            return Ok(IngestOutcome::Held(
                "card channel or speaking seat no longer available".into(),
            ));
        };
        channel
    } else {
        membership::observe_chat(
            pool,
            membership::ObservedChat {
                platform: inbound.platform,
                chat_id: &inbound.chat_id,
                thread_id: &inbound.thread_id,
                kind: inbound.kind,
                title: &inbound.title,
            },
            &inbound.bot_id,
            false,
        )
        .await?
    };
    runtime.set_has_channels(true);
    let role = records::upsert_participant(pool, &inbound).await?;
    let role = if inbound.sender_is_operator && !(card_channel_id.is_some() && role == "blocked") {
        "operator".to_owned()
    } else {
        role
    };

    let channel_id = channel.id.as_str();
    let message = &inbound;
    let hold = |reason: String| async move {
        let inserted =
            records::record_inbound(pool, channel_id, message, Some(&reason), false).await?;
        Ok::<_, rushdino_common::AppError>(if inserted.is_some() {
            IngestOutcome::Held(reason)
        } else {
            IngestOutcome::Duplicate
        })
    };
    if let Err(err) = crate::input_guard::validate_inbound_text(&inbound.text) {
        return hold(err.to_string()).await;
    }
    if channel.state != "active" {
        return hold(format!("channel is {}", channel.state)).await;
    }
    if role == "blocked" {
        return hold("sender is blocked".to_owned()).await;
    }
    if card_channel_id.is_none()
        && task_delivery::channel_answer(pool, channel_platforms, channel_id, &inbound).await?
    {
        return Ok(IngestOutcome::Observed);
    }
    let seats =
        records::seats_with_accounts(pool, channel_platforms, &channel.id, &channel.platform)
            .await?;
    let chosen = if card_channel_id.is_some() {
        routing::choose_card(&seats, &inbound.bot_id)
    } else {
        routing::choose(&seats, &inbound)
    };
    let telegram_group = inbound.platform == "telegram" && inbound.kind != ChannelKind::Dm;
    let another_account_can_speak =
        card_channel_id.is_none() && telegram_group && seats.iter().any(|s| s.role != "observer");
    if chosen.is_none() && !another_account_can_speak {
        return hold("no seated bot answers this message".to_owned()).await;
    }
    let Some(engine) = runtime.engine_opt() else {
        return hold("RushDino has no connected model provider".to_owned()).await;
    };
    let per_account = telegram_group
        && chosen
            .as_ref()
            .is_none_or(|c| c.attention == routing::Attention::Ambient);
    let Some(message_row_id) =
        records::record_inbound(pool, channel_id, &inbound, None, per_account).await?
    else {
        return Ok(IngestOutcome::Duplicate);
    };
    let Some(chosen) = chosen else {
        return Ok(IngestOutcome::Observed);
    };
    let platform = channel_platforms
        .get(&channel.platform)
        .map(|adapter| adapter.as_ref());
    let connection_id = platform
        .and_then(|p| p.telegram_account_id(&chosen.seat.bot_id))
        .map(|account| format!("telegram:{account}"));
    if inbound.kind != ChannelKind::Dm && chosen.attention == routing::Attention::Ambient {
        let engine_jev = engine.jev();
        let jev = jev_override.or(engine_jev.as_deref());
        if let Some(jev) = jev {
            if reply_gate::evaluate(
                jev,
                pool,
                engine.agent_manager(),
                &channel,
                &seats,
                chosen.seat,
                &inbound,
                &role,
                &message_row_id,
                connection_id.as_deref(),
            )
            .await
                == reply_gate::GateDecision::Skip
            {
                records::mark_inbound_skipped(pool, &message_row_id).await?;
                return Ok(IngestOutcome::Skipped {
                    bot_id: chosen.seat.bot_id.clone(),
                });
            }
        }
    }
    if let Some(connection_id) = connection_id {
        sqlx::query("INSERT OR IGNORE INTO context_channel_accounts(inbound_id,recipient,connection_id) VALUES (?,?,?)")
            .bind(&message_row_id).bind(&chosen.seat.bot_id).bind(connection_id).execute(pool).await?;
    }
    let card = channel_header::build(&channel_header::CardInput {
        platform,
        channel: &channel,
        seats: &seats,
        bot_id: &chosen.seat.bot_id,
        sender_name: &inbound.sender_name,
        sender_username: inbound.sender_username.as_deref(),
        sender_role: &role,
        attention: (inbound.kind != ChannelKind::Dm).then_some(chosen.attention),
        telegram_group: telegram_group.then_some(channel_header::TelegramGroupMessage {
            message_id: &inbound.message_id,
            reply_to_message_id: inbound.reply_to_message_id.as_deref(),
            sender_user_id: &inbound.sender_user_id,
        }),
    });
    let Some(agent_message_id) = engine
        .enqueue_channel_turn_once(ChannelTurnInput {
            channel_id: &channel.id,
            inbound_id: &message_row_id,
            channel_title: &channel.title,
            bot_id: &chosen.seat.bot_id,
            text: &inbound.text,
            card: &card,
        })
        .await?
    else {
        return Ok(IngestOutcome::Duplicate);
    };
    runtime.notify_channel_outbox();
    Ok(IngestOutcome::Routed {
        bot_id: chosen.seat.bot_id.clone(),
        agent_message_id,
    })
}

pub(crate) enum GroupMembershipChange {
    OperatorInvite,
    Present,
    Left,
}

/// Records a bot joining or leaving a group without creating a message or a turn.
pub(crate) async fn group_membership(
    runtime: &RuntimeState,
    bot_id: &str,
    chat_id: &str,
    title: &str,
    change: GroupMembershipChange,
) -> Result<()> {
    let pool = runtime.pool();
    if let GroupMembershipChange::Left = change {
        remove_group_seats(pool.as_ref(), chat_id, Some(bot_id)).await?;
    } else {
        membership::observe_chat(
            pool.as_ref(),
            membership::ObservedChat {
                platform: "telegram",
                chat_id,
                thread_id: "",
                kind: ChannelKind::Group,
                title,
            },
            bot_id,
            matches!(change, GroupMembershipChange::OperatorInvite),
        )
        .await?;
        runtime.set_has_channels(true);
    }
    Ok(())
}

/// The account usernames `@mentioned` in `text`, lowercased and without `@`.
pub fn mentioned_usernames(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    for (index, _) in text.match_indices('@') {
        let before = text[..index].chars().next_back();
        if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
            continue;
        }
        let name: String = text[index + 1..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if !name.is_empty() {
            let lower = name.to_ascii_lowercase();
            if !names.contains(&lower) {
                names.push(lower);
            }
        }
    }
    names
}

#[cfg(test)]
#[path = "channels_tests.rs"]
mod tests;
