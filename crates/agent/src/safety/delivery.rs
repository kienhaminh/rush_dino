//! Single source of truth for proactive destination eligibility and delivery across
//! `InboxDispatcher::publish_routine_result`, `HeartbeatStore::finish_with_policy`,
//! `AttentionGuard::flush_due_deferred`, and `AgentLoopStore::origin_chat_available`.

use chrono::{DateTime, Utc};
use rushdino_common::{
    models::{Message, Role},
    Result,
};
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::{
    agent_message_store::{insert_structured, SendMessageOptions},
    conversation::ConversationManager,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DestinationTarget {
    UserChat,
    DesktopPeer {
        peer: String,
    },
    TelegramDm {
        bot_id: String,
        account_id: String,
        chat_id: i64,
    },
    Channel {
        channel_id: String,
    },
}

/// Parses `telegram-dm:<bot>:<account>:<chat_id>` into validated components.
pub(crate) fn parse_telegram_dm(destination: &str) -> Option<(String, String, i64)> {
    let mut parts = destination.split(':');
    if parts.next()? != "telegram-dm" {
        return None;
    }
    let bot_id = parts.next()?.trim();
    let account_id = parts.next()?.trim();
    let chat_id_str = parts.next()?.trim();
    if parts.next().is_some() || bot_id.is_empty() || account_id.parse::<u64>().is_err() {
        return None;
    }
    let chat_id = chat_id_str.parse::<i64>().ok()?;
    Some((bot_id.to_owned(), account_id.to_owned(), chat_id))
}

/// Verifies whether `destination` is an active, eligible target for proactive delivery
/// (optionally checking active `channel_seats` membership for `bot_id` on channels).
pub(crate) async fn destination_target_in(
    tx: &mut SqliteConnection,
    destination: &str,
    bot_id: Option<&str>,
) -> Result<Option<DestinationTarget>> {
    if let Some(channel_id) = crate::channel_turn::channel_of_conversation(destination) {
        let active: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM channels WHERE id = ?1 AND state = 'active')",
        )
        .bind(channel_id)
        .fetch_one(&mut *tx)
        .await?;
        if !active {
            return Ok(None);
        }
        if let Some(bot) = bot_id.filter(|b| !b.trim().is_empty()) {
            let seated: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM channel_seats WHERE channel_id = ?1 AND bot_id = ?2)",
            )
            .bind(channel_id)
            .bind(bot)
            .fetch_one(&mut *tx)
            .await?;
            if !seated {
                return Ok(None);
            }
        }
        return Ok(Some(DestinationTarget::Channel {
            channel_id: channel_id.to_owned(),
        }));
    }

    if let Some(peer) = destination.strip_prefix("desktop-peer:") {
        if peer.trim().is_empty() {
            return Ok(None);
        }
        let eligible: bool = sqlx::query_scalar(
            "SELECT EXISTS( \
                 SELECT 1 FROM conversations c \
                 WHERE c.id = ?1 AND c.owner_id = 'local' AND c.kind = 'user' \
                   AND c.parent_id IS NULL AND c.source = 'desktop_peer' AND c.archived_at IS NULL \
                   AND EXISTS (SELECT 1 FROM bots b WHERE b.id = ?2 AND b.is_main = 0 AND b.inbox_enabled = 1) \
             )",
        )
        .bind(destination)
        .bind(peer)
        .fetch_one(&mut *tx)
        .await?;
        return Ok(eligible.then(|| DestinationTarget::DesktopPeer {
            peer: peer.to_owned(),
        }));
    }

    if let Some((dm_bot, account_id, chat_id)) = parse_telegram_dm(destination) {
        let eligible: bool = sqlx::query_scalar(
            "SELECT EXISTS( \
                 SELECT 1 FROM conversations c \
                 WHERE c.id = ?1 AND c.owner_id = 'local' AND c.kind = 'user' \
                   AND c.parent_id IS NULL AND c.source = 'telegram_dm' AND c.archived_at IS NULL \
                   AND EXISTS ( \
                       SELECT 1 FROM bot_telegram_connections t \
                       WHERE t.agent_id = ?2 AND t.enabled = 1 AND t.allowed_chat_id = ?3 \
                   ) \
             )",
        )
        .bind(destination)
        .bind(&dm_bot)
        .bind(chat_id)
        .fetch_one(&mut *tx)
        .await?;
        return Ok(eligible.then_some(DestinationTarget::TelegramDm {
            bot_id: dm_bot,
            account_id,
            chat_id,
        }));
    }

    let eligible: bool = sqlx::query_scalar(
        "SELECT EXISTS( \
             SELECT 1 FROM conversations \
             WHERE id = ?1 AND owner_id = 'local' AND kind = 'user' \
               AND parent_id IS NULL AND source IN ('desktop', 'session') AND archived_at IS NULL \
         )",
    )
    .bind(destination)
    .fetch_one(&mut *tx)
    .await?;
    Ok(eligible.then_some(DestinationTarget::UserChat))
}

/// Inserts a proactive delivery into the canonical table(s) for `target`.
/// Returns `true` when a new message row was inserted.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn deliver_proactive_in(
    tx: &mut SqliteConnection,
    conversations: &ConversationManager,
    target: &DestinationTarget,
    destination: &str,
    bot_id: &str,
    msg_id: &str,
    body: &str,
    reply_to_message_id: Option<&str>,
    now: DateTime<Utc>,
    notify_progress: bool,
) -> Result<bool> {
    let now_str = now.to_rfc3339();
    match target {
        DestinationTarget::Channel { channel_id } => {
            let res = sqlx::query(
                "INSERT OR IGNORE INTO channel_messages \
                 (id, channel_id, direction, bot_id, text, state, source_ref, created_at, updated_at) \
                 VALUES (?1, ?2, 'out', ?3, ?4, 'pending', ?5, ?6, ?6)",
            )
            .bind(Uuid::new_v4().to_string())
            .bind(channel_id)
            .bind(bot_id)
            .bind(body)
            .bind(msg_id)
            .bind(&now_str)
            .execute(&mut *tx)
            .await?;
            Ok(res.rows_affected() > 0)
        }
        DestinationTarget::DesktopPeer { peer } => {
            insert_structured(
                &mut *tx,
                SendMessageOptions {
                    id: Some(msg_id.to_owned()),
                    from: peer.clone(),
                    to: "operator".to_owned(),
                    content: body.to_owned(),
                    kind: Some("deliverable".to_owned()),
                    reply_to_message_id: reply_to_message_id.map(str::to_owned),
                    ..Default::default()
                },
            )
            .await?;
            sqlx::query("UPDATE conversations SET updated_at = ?2 WHERE id = ?1")
                .bind(destination)
                .bind(&now_str)
                .execute(&mut *tx)
                .await?;
            Ok(true)
        }
        DestinationTarget::TelegramDm {
            bot_id: dm_bot,
            account_id,
            chat_id,
        } => {
            let message = Message::new(msg_id.to_owned(), Role::Assistant, body.to_owned());
            let inserted = conversations
                .insert_message(&mut *tx, destination, &message, notify_progress)
                .await?;
            if inserted {
                sqlx::query(
                    "INSERT OR IGNORE INTO telegram_scheduled_messages \
                     (id, bot_id, account_id, chat_id, request_id, text, due_at, due_time, state, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'pending', ?8, ?8)",
                )
                .bind(Uuid::new_v4().to_string())
                .bind(dm_bot)
                .bind(account_id)
                .bind(*chat_id)
                .bind(msg_id)
                .bind(body)
                .bind(now.timestamp_millis())
                .bind(&now_str)
                .execute(&mut *tx)
                .await?;
                sqlx::query("UPDATE conversations SET updated_at = ?2 WHERE id = ?1")
                    .bind(destination)
                    .bind(&now_str)
                    .execute(&mut *tx)
                    .await?;
            }
            Ok(inserted)
        }
        DestinationTarget::UserChat => {
            let message = Message::new(msg_id.to_owned(), Role::Assistant, body.to_owned());
            let inserted = conversations
                .insert_message(&mut *tx, destination, &message, notify_progress)
                .await?;
            if inserted {
                if !notify_progress {
                    rushdino_common::user_notifications::record_outcome(&mut *tx, msg_id).await?;
                }
                sqlx::query("UPDATE conversations SET updated_at = ?2 WHERE id = ?1")
                    .bind(destination)
                    .bind(&now_str)
                    .execute(&mut *tx)
                    .await?;
            }
            Ok(inserted)
        }
    }
}
