//! The channel gateway: outside chats, the bots seated in them, routing, the channel card and
//! the outbox (docs/features/channels.md).

mod card;
mod outbox;
mod records;
mod routing;

use chrono::Utc;
use uuid::Uuid;

use rushdino_agent::ChannelTurnInput;
use rushdino_common::Result;

use crate::state::AppState;

pub use outbox::{recover_interrupted_sends, spawn_outbox_worker, tick as outbox_tick};
pub(crate) use records::{
    get_channel, list_channel_messages, list_channels, set_participant_role, set_seat_role,
    update_channel, ChannelUpdate,
};
pub use records::{
    ChannelMessageView, ChannelSeatView, ChannelView, ParticipantView, CHANNEL_STATES,
    PARTICIPANT_ROLES, SEAT_ROLES,
};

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
    /// Another account already delivered this message.
    Duplicate,
    /// Kept, but no turn runs: the channel is not active, the sender is blocked, or no seat answers.
    Held(String),
    /// Queued for this bot.
    Routed {
        bot_id: String,
        agent_message_id: String,
    },
}

/// Records an inbound message and, when the channel is active, queues it for one seated bot.
pub async fn ingest(state: &AppState, inbound: InboundMessage) -> Result<IngestOutcome> {
    let pool = state.pool();
    let pool = pool.as_ref();
    let channel = records::upsert_channel(pool, &inbound).await?;
    records::ensure_seat(pool, &channel.id, &inbound.bot_id).await?;
    let role = records::upsert_participant(pool, &inbound).await?;
    let role = if inbound.sender_is_operator {
        "operator".to_owned()
    } else {
        role
    };

    let message_row_id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    let inserted = sqlx::query(
        "INSERT OR IGNORE INTO channel_messages \
         (id, channel_id, direction, platform_message_id, sender_user_id, sender_name, \
          reply_to_platform_message_id, text, state, created_at, updated_at) \
         VALUES (?1, ?2, 'in', ?3, ?4, ?5, ?6, ?7, 'received', ?8, ?8)",
    )
    .bind(&message_row_id)
    .bind(&channel.id)
    .bind(&inbound.message_id)
    .bind(&inbound.sender_user_id)
    .bind(&inbound.sender_name)
    .bind(&inbound.reply_to_message_id)
    .bind(&inbound.text)
    .bind(&now)
    .execute(pool)
    .await?
    .rows_affected();
    if inserted == 0 {
        return Ok(IngestOutcome::Duplicate);
    }

    let row_id = message_row_id.as_str();
    let hold = |reason: String| async move {
        records::mark_inbound(pool, row_id, "held", None, None, Some(&reason)).await?;
        Ok::<_, rushdino_common::AppError>(IngestOutcome::Held(reason))
    };
    if channel.state != "active" {
        return hold(format!("channel is {}", channel.state)).await;
    }
    if role == "blocked" {
        return hold("sender is blocked".to_owned()).await;
    }
    let seats = records::seats_with_accounts(pool, &channel.id).await?;
    let Some(chosen) = routing::choose(&seats, &inbound) else {
        return hold("no seated bot answers this message".to_owned()).await;
    };
    let Some(engine) = state.engine_opt() else {
        return hold("RushDino has no connected model provider".to_owned()).await;
    };
    let card = card::build(&card::CardInput {
        channel: &channel,
        seats: &seats,
        bot_id: &chosen.bot_id,
        sender_name: &inbound.sender_name,
        sender_username: inbound.sender_username.as_deref(),
        sender_role: &role,
    });
    let agent_message_id = engine
        .enqueue_channel_turn(ChannelTurnInput {
            channel_id: &channel.id,
            channel_title: &channel.title,
            bot_id: &chosen.bot_id,
            text: &inbound.text,
            card: &card,
        })
        .await?;
    records::mark_inbound(
        pool,
        &message_row_id,
        "routed",
        Some(&chosen.bot_id),
        Some(&agent_message_id),
        None,
    )
    .await?;
    Ok(IngestOutcome::Routed {
        bot_id: chosen.bot_id.clone(),
        agent_message_id,
    })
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
