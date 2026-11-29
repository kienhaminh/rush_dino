//! Outgoing channel messages: bots' answers, Main's `send_user` messages in a channel
//! conversation, and `channel_send`, each sent at most once (docs/features/channels.md#speaking-out).

use std::time::Duration;

use chrono::Utc;
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use rushdino_agent::{agent_manager::MAIN_BOT_ID, channel_turn};
use rushdino_common::Result;

use crate::state::AppState;

const TICK: Duration = Duration::from_millis(750);
const BATCH: i64 = 50;

/// Marks sends a crash interrupted as failed instead of sending them again.
pub async fn recover_interrupted_sends(pool: &SqlitePool) -> Result<()> {
    sqlx::query(
        "UPDATE channel_messages SET state = 'failed', \
         error = 'interrupted before delivery was confirmed', updated_at = ?1 \
         WHERE direction = 'out' AND state = 'sending'",
    )
    .bind(Utc::now().to_rfc3339())
    .execute(pool)
    .await?;
    Ok(())
}

/// Starts the outbox loop once per app.
pub fn spawn_outbox_worker(state: AppState) {
    tokio::spawn(async move {
        if let Err(error) = recover_interrupted_sends(state.pool().as_ref()).await {
            tracing::warn!(%error, "failed to recover interrupted channel sends");
        }
        loop {
            if let Err(error) = tick(&state).await {
                tracing::warn!(%error, "channel outbox tick failed");
            }
            tokio::time::sleep(TICK).await;
        }
    });
}

/// One pass: queue what bots said, then send what is queued.
pub async fn tick(state: &AppState) -> Result<()> {
    let pool = state.pool();
    queue_main_notifications(pool.as_ref()).await?;
    queue_replies(pool.as_ref()).await?;
    send_pending(state).await
}

async fn insert_out(
    pool: &SqlitePool,
    channel_id: &str,
    bot_id: &str,
    text: &str,
    reply_to: Option<&str>,
    source_ref: &str,
    state: &str,
) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT OR IGNORE INTO channel_messages \
         (id, channel_id, direction, bot_id, reply_to_platform_message_id, text, state, source_ref, created_at, updated_at) \
         VALUES (?1, ?2, 'out', ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(channel_id)
    .bind(bot_id)
    .bind(reply_to)
    .bind(text.trim())
    .bind(state)
    .bind(source_ref)
    .bind(&now)
    .execute(pool)
    .await?;
    Ok(())
}

/// Main speaks in a channel conversation through `send_user` and its run outcome.
async fn queue_main_notifications(pool: &SqlitePool) -> Result<()> {
    let rows = sqlx::query(
        "SELECT un.id, un.text, c.id AS channel_id, \
            (SELECT m.platform_message_id FROM channel_messages m \
             WHERE m.channel_id = c.id AND m.direction = 'in' AND m.bot_id = ?1 AND m.state = 'routed' \
             ORDER BY m.created_at DESC LIMIT 1) AS reply_to \
         FROM user_notifications un JOIN channels c ON c.conversation_id = un.conversation_id \
         WHERE NOT EXISTS (SELECT 1 FROM channel_messages cm WHERE cm.source_ref = 'notification:' || un.id) \
         ORDER BY un.created_at LIMIT ?2",
    )
    .bind(MAIN_BOT_ID)
    .bind(BATCH)
    .fetch_all(pool)
    .await?;
    for row in rows {
        let id: String = row.get("id");
        let text: String = row.get("text");
        let channel_id: String = row.get("channel_id");
        let reply_to: Option<String> = row.get("reply_to");
        let state = if channel_turn::is_no_reply(&text) {
            "skipped"
        } else {
            "pending"
        };
        insert_out(
            pool,
            &channel_id,
            MAIN_BOT_ID,
            &text,
            reply_to.as_deref(),
            &format!("notification:{id}"),
            state,
        )
        .await?;
    }
    Ok(())
}

/// A bot's final answer to a channel message.
async fn queue_replies(pool: &SqlitePool) -> Result<()> {
    let rows = sqlx::query(
        "SELECT am.id, am.from_agent, am.to_agent, am.content, \
            inb.platform_message_id AS reply_to, inb.created_at AS asked_at, c.id AS channel_id \
         FROM agent_messages am \
         JOIN channels c ON am.to_agent = 'channel:' || c.id \
         LEFT JOIN channel_messages inb ON inb.agent_message_id = am.reply_to_message_id AND inb.direction = 'in' \
         WHERE am.to_agent LIKE 'channel:%' AND am.reply_to_message_id IS NOT NULL \
           AND NOT EXISTS (SELECT 1 FROM channel_messages cm WHERE cm.source_ref = 'agent_message:' || am.id) \
         ORDER BY am.created_at LIMIT ?1",
    )
    .bind(BATCH)
    .fetch_all(pool)
    .await?;
    for row in rows {
        let id: String = row.get("id");
        let bot_id: String = row.get("from_agent");
        let content: String = row.get("content");
        let channel_id: String = row.get("channel_id");
        let reply_to: Option<String> = row.get("reply_to");
        let asked_at: Option<String> = row.get("asked_at");
        // Main already spoke through its notifications for this message; its return value repeats it.
        let main_spoke = bot_id == MAIN_BOT_ID
            && sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT 1 FROM channel_messages WHERE channel_id = ?1 AND direction = 'out' \
                 AND source_ref LIKE 'notification:%' AND created_at >= COALESCE(?2, ''))",
            )
            .bind(&channel_id)
            .bind(&asked_at)
            .fetch_one(pool)
            .await?;
        let state = if main_spoke || channel_turn::is_no_reply(&content) {
            "skipped"
        } else {
            "pending"
        };
        insert_out(
            pool,
            &channel_id,
            &bot_id,
            &content,
            reply_to.as_deref(),
            &format!("agent_message:{id}"),
            state,
        )
        .await?;
    }
    Ok(())
}

async fn send_pending(state: &AppState) -> Result<()> {
    let pool = state.pool();
    let rows = sqlx::query(
        "SELECT m.id, m.bot_id, m.text, m.reply_to_platform_message_id, \
                c.platform, c.external_chat_id, c.external_thread_id, c.state AS channel_state \
         FROM channel_messages m JOIN channels c ON c.id = m.channel_id \
         WHERE m.direction = 'out' AND m.state = 'pending' ORDER BY m.created_at LIMIT ?1",
    )
    .bind(BATCH)
    .fetch_all(pool.as_ref())
    .await?;
    for row in rows {
        let id: String = row.get("id");
        let claimed = sqlx::query(
            "UPDATE channel_messages SET state = 'sending', updated_at = ?2 WHERE id = ?1 AND state = 'pending'",
        )
        .bind(&id)
        .bind(Utc::now().to_rfc3339())
        .execute(pool.as_ref())
        .await?
        .rows_affected();
        if claimed == 0 {
            continue;
        }
        let channel_state: String = row.get("channel_state");
        let result = if channel_state != "active" {
            Err(format!("channel is {channel_state}"))
        } else {
            let bot_id: Option<String> = row.get("bot_id");
            let platform: String = row.get("platform");
            match (bot_id, platform.as_str()) {
                (Some(bot_id), "telegram") => state
                    .telegram
                    .deliver(
                        state,
                        &bot_id,
                        &row.get::<String, _>("external_chat_id"),
                        &row.get::<String, _>("external_thread_id"),
                        row.get::<Option<String>, _>("reply_to_platform_message_id")
                            .as_deref(),
                        &row.get::<String, _>("text"),
                    )
                    .await
                    .map_err(|error| error.to_string()),
                (None, _) => Err("the sending bot no longer exists".to_owned()),
                (_, other) => Err(format!("no adapter for platform {other}")),
            }
        };
        let now = Utc::now().to_rfc3339();
        match result {
            Ok(platform_id) => {
                sqlx::query(
                    "UPDATE channel_messages SET state = 'sent', platform_message_id = ?2, error = NULL, updated_at = ?3 WHERE id = ?1",
                )
                .bind(&id)
                .bind(platform_id.map(|id| id.to_string()))
                .bind(&now)
                .execute(pool.as_ref())
                .await?;
            }
            Err(error) => {
                tracing::warn!(message = %id, %error, "channel message not delivered");
                sqlx::query(
                    "UPDATE channel_messages SET state = 'failed', error = ?2, updated_at = ?3 WHERE id = ?1",
                )
                .bind(&id)
                .bind(&error)
                .bind(&now)
                .execute(pool.as_ref())
                .await?;
            }
        }
    }
    Ok(())
}
