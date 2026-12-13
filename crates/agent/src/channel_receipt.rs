//! A channel turn's receipt: whether its bot may still speak in the Telegram group or topic the
//! turn came from, and how the turn's final public message is delivered
//! (docs/features/channels.md). `channel_delivery` and `channel_react` adapt it.

use sqlx::{SqliteConnection, SqlitePool};

use rushdino_common::{error::RefusalKind, AppError, Result};

use crate::{channel_turn::channel_of_context, tool_contract::ToolContext};

/// A receipt whose bot still holds a speaking seat in an active Telegram group or topic, while
/// the request that started the turn is still being processed.
#[derive(Debug, PartialEq, Eq)]
pub struct LiveReceipt {
    pub external_chat_id: String,
    /// The Telegram ID of the visible human message that started the turn; `None` when another
    /// bot gave this one the floor.
    pub person_message_id: Option<String>,
}

/// The live receipt `receipt` of `bot` in `channel`, or `None` once it no longer lets the bot
/// speak: the seat, the bot, its Telegram connection, the channel, the request and the trigger
/// (a routed message from an unblocked person, or a sent post that hands this bot the floor in
/// such a discussion) must all still hold.
pub async fn live_receipt(
    conn: &mut SqliteConnection,
    receipt: &str,
    bot: &str,
    channel: &str,
) -> Result<Option<LiveReceipt>> {
    let row: Option<(String, Option<String>)> = sqlx::query_as(
        "SELECT c.external_chat_id, d.platform_message_id FROM channel_message_turns t
         JOIN channel_messages m ON m.id=t.inbound_id
         JOIN channels c ON c.id=m.channel_id
         JOIN channel_seats s ON s.channel_id=c.id AND s.bot_id=t.bot_id AND s.role IN ('lead','member')
         JOIN bots b ON b.id=t.bot_id AND (b.is_main=1 OR b.inbox_enabled=1)
         JOIN bot_telegram_connections conn ON conn.agent_id=b.id AND conn.enabled=1
         JOIN agent_messages a ON a.id=t.agent_message_id AND a.to_agent=t.bot_id
         LEFT JOIN telegram_group_dialogue d ON d.position=m.rowid AND d.direction='in' AND d.message_number>0
         WHERE t.agent_message_id=?1 AND t.bot_id=?2 AND c.id=?3
           AND a.from_agent='channel:' || c.id AND a.kind='request' AND a.loop_id IS NULL AND a.state='processing'
           AND c.platform='telegram' AND c.kind IN ('group','topic') AND c.state='active'
           AND m.error IS NULL AND ((m.direction='in' AND m.state='routed' AND NOT EXISTS
             (SELECT 1 FROM channel_participants p WHERE p.platform='telegram' AND p.platform_user_id=m.sender_user_id AND p.role='blocked'))
             OR (m.direction='out' AND m.state='sent' AND m.next_bot_id=t.bot_id
                 AND EXISTS (SELECT 1 FROM channel_messages root WHERE root.id=m.discussion_root_id
                     AND root.channel_id=c.id AND root.direction='in' AND root.state='routed'
                     AND NOT EXISTS (SELECT 1 FROM channel_participants p WHERE p.platform='telegram'
                         AND p.platform_user_id=root.sender_user_id AND p.role='blocked'))))
         LIMIT 1",
    )
    .bind(receipt)
    .bind(bot)
    .bind(channel)
    .fetch_optional(conn)
    .await?;
    Ok(
        row.map(|(external_chat_id, person_message_id)| LiveReceipt {
            external_chat_id,
            person_message_id,
        }),
    )
}

fn not_live() -> AppError {
    AppError::Refused {
        kind: RefusalKind::Forbidden,
        code: "channel_delivery_not_available",
        message: "delivery choices need a live turn in an active Telegram group or topic where you can speak".into(),
    }
}

/// Saves how this turn's final public message is delivered: `next` gives another speaking bot
/// seated here the floor, `reply` makes it a Telegram reply to a visible message. The latest
/// choice replaces the previous one; nothing is posted.
pub async fn save_delivery_choice(
    pool: &SqlitePool,
    ctx: &ToolContext,
    next: Option<&str>,
    reply: Option<&str>,
) -> Result<()> {
    let invalid = |message: &str| AppError::Validation(message.to_owned());
    let receipt = ctx.channel_receipt_id.as_deref().ok_or_else(not_live)?;
    let channel = channel_of_context(ctx).ok_or_else(not_live)?;
    let actor = ctx.actor_id.as_str();
    if next.is_some_and(|id| id.is_empty() || id.trim() != id || id == actor) {
        return Err(invalid("next_bot_id must name another eligible bot"));
    }
    if reply.is_some_and(|id| {
        id.is_empty()
            || !id.bytes().all(|b| b.is_ascii_digit())
            || id.parse::<i64>().ok().is_none_or(|n| n <= 0)
    }) {
        return Err(invalid(
            "reply_to_message_id must be a positive Telegram message ID",
        ));
    }
    // Keep validation and replacement under one writer lock so seat and channel changes
    // cannot race the saved choice.
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    if live_receipt(&mut tx, receipt, actor, &channel)
        .await?
        .is_none()
    {
        return Err(not_live());
    }
    if let Some(id) = next {
        let eligible: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM channel_seats s JOIN bots b ON b.id=s.bot_id
             JOIN bot_telegram_connections conn ON conn.agent_id=b.id AND conn.enabled=1
             WHERE s.channel_id=?1 AND s.bot_id=?2 AND s.role IN ('lead','member')
               AND (b.is_main=1 OR b.inbox_enabled=1))",
        )
        .bind(&channel)
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        if !eligible {
            return Err(invalid(
                "next_bot_id must name another enabled speaking bot seated in this channel",
            ));
        }
    }
    if let Some(id) = reply {
        let visible: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM telegram_group_dialogue WHERE channel_id=?1 AND platform_message_id=?2 AND message_number>0)"
        ).bind(&channel).bind(id).fetch_one(&mut *tx).await?;
        if !visible {
            return Err(invalid(
                "reply_to_message_id must identify a visible public message in this channel",
            ));
        }
    }
    sqlx::query("INSERT INTO channel_delivery_choices (receipt_id,next_bot_id,reply_to_message_id) VALUES (?1,?2,?3)
                 ON CONFLICT(receipt_id) DO UPDATE SET next_bot_id=excluded.next_bot_id, reply_to_message_id=excluded.reply_to_message_id")
        .bind(receipt).bind(next).bind(reply).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}
