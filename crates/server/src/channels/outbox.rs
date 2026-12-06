//! Outgoing channel messages: bots' answers, Main's `send_user` messages in a channel
//! conversation, and `channel_send`, each sent at most once (docs/features/channels.md#speaking-out).

use std::{sync::Weak, time::Duration};

use chrono::Utc;
use sqlx::{Row, SqlitePool};

use rushdino_agent::{agent_manager::MAIN_BOT_ID, channel_turn};
use rushdino_common::Result;

use crate::runtime_state::RuntimeState;

use super::{
    platform::{ChannelPlatformRegistry, DeliveryError},
    records,
};

const SAFETY_TICK: Duration = Duration::from_secs(30);
const POST_COMMIT_RECHECK: Duration = Duration::from_millis(50);
const BATCH: i64 = 50;
const MAX_OUTBOX_ATTEMPTS: i64 = 3;
const MAX_RETRY_BACKOFF: Duration = Duration::from_secs(30);

/// Marks sends a crash interrupted as failed instead of sending them again.
pub async fn recover_interrupted_sends(pool: &SqlitePool) -> Result<()> {
    sqlx::query(
        "UPDATE channel_messages SET state = 'failed', \
         error = 'interrupted before delivery was confirmed', next_attempt_at = NULL, updated_at = ?1 \
         WHERE direction = 'out' AND state = 'sending'",
    )
    .bind(Utc::now().to_rfc3339())
    .execute(pool)
    .await?;
    Ok(())
}

/// Runs the cancellable outbox loop once per app using weak references to break reference cycles.
pub(crate) async fn run_outbox_worker(
    runtime: Weak<RuntimeState>,
    platforms: Weak<ChannelPlatformRegistry>,
    cancel: tokio_util::sync::CancellationToken,
) {
    let Some(rt) = runtime.upgrade() else {
        return;
    };
    if let Err(error) = recover_interrupted_sends(rt.pool().as_ref()).await {
        tracing::warn!(%error, "failed to recover interrupted channel sends");
    }
    let mut commit_rx = rt.conversation_commit_notifier().subscribe();
    drop(rt);
    let mut pending_recheck: Option<Duration> = None;
    loop {
        let (Some(rt), Some(registry)) = (runtime.upgrade(), platforms.upgrade()) else {
            break;
        };
        let notify = rt.channel_outbox_notify().clone();
        let mut wait_duration = pending_recheck.take().unwrap_or(SAFETY_TICK);
        tokio::select! {
            _ = cancel.cancelled() => break,
            res = tick(&rt, &registry) => {
                match res {
                    Ok(Some(delay)) => {
                        wait_duration = wait_duration.min(delay);
                    }
                    Ok(None) => {}
                    Err(error) => {
                        tracing::warn!(%error, "channel outbox tick failed");
                    }
                }
            }
        }
        let has_channels = rt.has_channels();
        drop(rt);
        drop(registry);
        let sleep = tokio::time::sleep(wait_duration);
        tokio::pin!(sleep);
        loop {
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = notify.notified() => break,
                _ = &mut sleep => break,
                recv = commit_rx.recv() => {
                    if matches!(recv, Err(tokio::sync::broadcast::error::RecvError::Closed)) {
                        tokio::select! {
                            _ = cancel.cancelled() => return,
                            _ = notify.notified() => break,
                            _ = &mut sleep => break,
                        }
                    }
                    if has_channels {
                        // A run completion notification can land slightly before `inbox_dispatcher`
                        // inserts the channel reply row in `agent_messages`, so re-check once after 50ms.
                        pending_recheck = Some(POST_COMMIT_RECHECK);
                        break;
                    }
                }
            }
        }
    }
}

/// One pass: short-circuit if no channels exist, otherwise queue what bots said and send what is queued.
async fn tick(
    runtime: &RuntimeState,
    platforms: &ChannelPlatformRegistry,
) -> Result<Option<Duration>> {
    let pool = runtime.pool();
    let has_channels: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM channels LIMIT 1)")
            .fetch_one(pool.as_ref())
            .await?;
    runtime.set_has_channels(has_channels);
    if !has_channels {
        return Ok(None);
    }
    queue_main_notifications(pool.as_ref()).await?;
    queue_replies(pool.as_ref()).await?;
    send_pending(pool.as_ref(), platforms).await?;
    let now_unix = Utc::now().timestamp();
    let next_attempt: Option<i64> = sqlx::query_scalar(
        "SELECT MIN(next_attempt_at) FROM channel_messages \
         WHERE direction = 'out' AND state = 'pending' AND next_attempt_at > ?1",
    )
    .bind(now_unix)
    .fetch_one(pool.as_ref())
    .await?;
    Ok(next_attempt.map(|ts| Duration::from_secs(ts.saturating_sub(now_unix).max(1) as u64)))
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
        records::insert_outbound(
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
        records::insert_outbound(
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

pub(super) async fn send_pending(
    pool: &SqlitePool,
    platforms: &ChannelPlatformRegistry,
) -> Result<()> {
    let now_unix = Utc::now().timestamp();
    let rows = sqlx::query(
        "SELECT m.id, m.bot_id, m.text, m.reply_to_platform_message_id, m.attempts, \
                c.platform, c.external_chat_id, c.external_thread_id, c.state AS channel_state \
         FROM channel_messages m JOIN channels c ON c.id = m.channel_id \
         WHERE m.direction = 'out' AND m.state = 'pending' \
           AND (m.next_attempt_at IS NULL OR m.next_attempt_at <= ?1) \
         ORDER BY m.created_at LIMIT ?2",
    )
    .bind(now_unix)
    .bind(BATCH)
    .fetch_all(pool)
    .await?;
    for row in rows {
        let id: String = row.get("id");
        let claimed = sqlx::query(
            "UPDATE channel_messages SET state = 'sending', updated_at = ?2 WHERE id = ?1 AND state = 'pending'",
        )
        .bind(&id)
        .bind(Utc::now().to_rfc3339())
        .execute(pool)
        .await?
        .rows_affected();
        if claimed == 0 {
            continue;
        }
        let channel_state: String = row.get("channel_state");
        let result = if channel_state != "active" {
            Err(DeliveryError::Permanent(format!(
                "channel is {channel_state}"
            )))
        } else {
            let bot_id: Option<String> = row.get("bot_id");
            let platform: String = row.get("platform");
            match (bot_id, platforms.get(platform.as_str())) {
                (Some(bot_id), Some(adapter)) => {
                    adapter
                        .deliver(
                            &bot_id,
                            &row.get::<String, _>("external_chat_id"),
                            &row.get::<String, _>("external_thread_id"),
                            row.get::<Option<String>, _>("reply_to_platform_message_id")
                                .as_deref(),
                            &row.get::<String, _>("text"),
                        )
                        .await
                }
                (None, _) => Err(DeliveryError::Permanent(
                    "the sending bot no longer exists".to_owned(),
                )),
                (_, None) => Err(DeliveryError::Permanent(format!(
                    "no adapter for platform {platform}"
                ))),
            }
        };
        let now = Utc::now().to_rfc3339();
        match result {
            Ok(platform_id) => {
                sqlx::query(
                    "UPDATE channel_messages SET state = 'sent', platform_message_id = ?2, error = NULL, next_attempt_at = NULL, updated_at = ?3 WHERE id = ?1",
                )
                .bind(&id)
                .bind(platform_id)
                .bind(&now)
                .execute(pool)
                .await?;
            }
            Err(DeliveryError::Transient {
                message,
                retry_after,
            }) => {
                let current_attempts: i64 = row.get("attempts");
                let attempts = current_attempts.saturating_add(1);
                if attempts < MAX_OUTBOX_ATTEMPTS {
                    let delay = retry_after
                        .unwrap_or_else(|| {
                            Duration::from_secs(
                                2u64.saturating_pow(attempts.try_into().unwrap_or(1)),
                            )
                        })
                        .min(MAX_RETRY_BACKOFF);
                    let delay_secs = if delay.is_zero() {
                        0
                    } else {
                        i64::try_from(delay.as_secs().max(1)).unwrap_or(i64::MAX)
                    };
                    let next_attempt_at = Utc::now().timestamp().saturating_add(delay_secs);
                    tracing::warn!(
                        message = %id,
                        attempt = attempts,
                        delay_secs = delay_secs,
                        error = %message,
                        "transient channel delivery failure — scheduling bounded retry"
                    );
                    sqlx::query(
                        "UPDATE channel_messages SET state = 'pending', attempts = ?2, next_attempt_at = ?3, error = ?4, updated_at = ?5 WHERE id = ?1",
                    )
                    .bind(&id)
                    .bind(attempts)
                    .bind(next_attempt_at)
                    .bind(&message)
                    .bind(&now)
                    .execute(pool)
                    .await?;
                } else {
                    tracing::warn!(message = %id, error = %message, "channel message not delivered after retries");
                    sqlx::query(
                        "UPDATE channel_messages SET state = 'failed', attempts = ?2, next_attempt_at = NULL, error = ?3, updated_at = ?4 WHERE id = ?1",
                    )
                    .bind(&id)
                    .bind(attempts)
                    .bind(&message)
                    .bind(&now)
                    .execute(pool)
                    .await?;
                }
            }
            Err(DeliveryError::Permanent(error)) => {
                tracing::warn!(message = %id, %error, "channel message not delivered");
                sqlx::query(
                    "UPDATE channel_messages SET state = 'failed', next_attempt_at = NULL, error = ?2, updated_at = ?3 WHERE id = ?1",
                )
                .bind(&id)
                .bind(&error)
                .bind(&now)
                .execute(pool)
                .await?;
            }
        }
    }
    Ok(())
}
