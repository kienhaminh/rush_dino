//! Outgoing channel messages: bots' answers, Main's `send_user` messages in a channel
//! conversation, and `channel_send`, each sent at most once (docs/features/channels.md#speaking-out).

use std::{sync::Weak, time::Duration};

use chrono::Utc;
use sqlx::{Row, SqlitePool};

use rushdino_agent::channel_turn;
use rushdino_common::Result;

use crate::runtime_state::RuntimeState;

use super::{
    media,
    platform::{ChannelPlatformRegistry, DeliveryError},
    records,
};

const SAFETY_TICK: Duration = Duration::from_secs(30);
const POST_COMMIT_RECHECK: Duration = Duration::from_millis(50);
const BATCH: i64 = 50;
const MAX_OUTBOX_ATTEMPTS: i64 = 3;
const MAX_RETRY_BACKOFF: Duration = Duration::from_secs(30);

#[cfg(test)]
#[path = "outbox_threading_tests.rs"]
mod threading_tests;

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
    if let Err(error) = super::schedule::recover_interrupted(rt.pool().as_ref()).await {
        tracing::warn!(%error, "failed to recover interrupted scheduled messages");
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

/// Paired DMs can have reminders even when there are no outside channels.
async fn tick(
    runtime: &RuntimeState,
    platforms: &ChannelPlatformRegistry,
) -> Result<Option<Duration>> {
    let pool = runtime.pool();
    if let Err(error) = super::schedule::send_due(pool.as_ref(), platforms).await {
        tracing::warn!(%error, "failed to process scheduled Telegram messages");
    }
    let has_channels: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM channels LIMIT 1)")
        .fetch_one(pool.as_ref())
        .await?;
    runtime.set_has_channels(has_channels);
    if !has_channels {
        return Ok(None);
    }
    queue_main_notifications(pool.as_ref()).await?;
    queue_replies(pool.as_ref()).await?;
    send_pending(pool.as_ref(), platforms).await?;
    super::peer_discussion::dispatch(runtime, platforms).await?;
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
    let main_id = rushdino_common::bot_identity::main_id(pool).await?;
    let rows = sqlx::query(
        "SELECT un.id, un.text, c.id AS channel_id, \
            CASE WHEN turn.run_id IS NOT NULL THEN trigger_message.platform_message_id ELSE \
            (SELECT m.platform_message_id FROM channel_messages m \
             WHERE m.channel_id = c.id AND m.direction = 'in' AND m.bot_id = ?1 AND m.state = 'routed' \
             ORDER BY m.created_at DESC LIMIT 1) END AS reply_to \
         FROM user_notifications un JOIN channels c ON c.conversation_id = un.conversation_id \
         LEFT JOIN channel_turn_runs turn ON turn.run_id = un.run_id \
         LEFT JOIN channel_messages trigger_message ON trigger_message.id = turn.inbound_id \
             AND trigger_message.channel_id = c.id \
         WHERE NOT EXISTS (SELECT 1 FROM channel_messages cm WHERE cm.source_ref = 'notification:' || un.id) \
         ORDER BY un.created_at LIMIT ?2",
    )
    .bind(&main_id)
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
        records::Outbound {
            channel_id: &channel_id,
            bot_id: &main_id,
            text: &text,
            trigger_message_id: reply_to.as_deref(),
            ..Default::default()
        }
        .queue(pool, &format!("notification:{id}"), state)
        .await?;
    }
    Ok(())
}

/// A bot's final answer to a channel message.
async fn queue_replies(pool: &SqlitePool) -> Result<()> {
    let main_id = rushdino_common::bot_identity::main_id(pool).await?;
    let rows = sqlx::query(
        "SELECT am.id, am.from_agent, am.content, c.id AS channel_id,
                trigger.id AS trigger_id, trigger.platform_message_id AS trigger_message_id,
                CASE WHEN c.platform='telegram' AND c.kind IN ('group','topic')
                     THEN CASE trigger.direction WHEN 'in' THEN trigger.id ELSE trigger.discussion_root_id END END AS root_id,
                choice.receipt_id, choice.next_bot_id, choice.reply_to_message_id AS telegram_reply_to
         FROM agent_messages am JOIN channels c ON am.to_agent = 'channel:' || c.id
         LEFT JOIN channel_message_turns turn ON turn.agent_message_id=am.reply_to_message_id AND turn.bot_id=am.from_agent
         LEFT JOIN channel_messages trigger ON trigger.channel_id=c.id AND trigger.id=COALESCE(turn.inbound_id,
             (SELECT legacy.id FROM channel_messages legacy WHERE legacy.channel_id=c.id AND legacy.direction='in'
              AND legacy.agent_message_id=am.reply_to_message_id LIMIT 1), am.reply_to_message_id)
             AND (turn.agent_message_id IS NOT NULL OR trigger.direction='in')
         LEFT JOIN channel_delivery_choices choice ON choice.receipt_id=turn.agent_message_id
         WHERE am.to_agent LIKE 'channel:%' AND am.reply_to_message_id IS NOT NULL
           AND NOT EXISTS (SELECT 1 FROM channel_messages cm WHERE cm.source_ref='agent_message:' || am.id)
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
        let trigger: Option<String> = row.get("trigger_id");
        let trigger_message_id: Option<String> = row.get("trigger_message_id");
        let root_id: Option<String> = row.get("root_id");
        let quote: Option<String> = row.get("telegram_reply_to");
        let next_bot: Option<String> = if root_id.is_some()
            && row.get::<Option<String>, _>("receipt_id").is_none()
        {
            super::peer_discussion::addressed_question(pool, &channel_id, &bot_id, &content).await?
        } else {
            row.get("next_bot_id")
        };
        let post = records::Outbound {
            channel_id: &channel_id,
            bot_id: &bot_id,
            text: &content,
            trigger_message_id: trigger_message_id.as_deref(),
            root_id: root_id.as_deref(),
            next_bot_id: next_bot.as_deref(),
            telegram_reply_to: quote.as_deref(),
        };
        let already_posted = if bot_id == main_id {
            sqlx::query_scalar::<_, Option<String>>(
                "SELECT CASE WHEN EXISTS(SELECT 1 FROM channel_turn_runs WHERE inbound_id=?3)
                 THEN (SELECT un.id FROM channel_turn_runs turn JOIN user_notifications un ON un.run_id=turn.run_id
                       WHERE turn.inbound_id=?3 AND un.text=?2 ORDER BY un.rowid DESC LIMIT 1)
                 ELSE (SELECT un.id FROM channel_messages out JOIN user_notifications un ON out.source_ref='notification:' || un.id
                       WHERE out.channel_id=?1 AND out.direction='out' AND out.reply_to_platform_message_id=?4 AND out.text=?2
                       ORDER BY un.rowid DESC LIMIT 1) END",
            )
            .bind(&channel_id).bind(&content).bind(&trigger).bind(&trigger_message_id)
            .fetch_one(pool).await?
        } else {
            None
        };
        let silent = channel_turn::is_no_reply(&content);
        if let Some(notification) = &already_posted {
            post.queue(
                pool,
                &format!("notification:{notification}"),
                if silent { "skipped" } else { "pending" },
            )
            .await?;
        }
        let state = if already_posted.is_some() || silent {
            "skipped"
        } else {
            "pending"
        };
        post.queue(pool, &format!("agent_message:{id}"), state)
            .await?;
    }
    Ok(())
}

pub(super) async fn send_pending(
    pool: &SqlitePool,
    platforms: &ChannelPlatformRegistry,
) -> Result<()> {
    let now_unix = Utc::now().timestamp();
    // Telegram group posts only quote a message when the speaking bot chose a target.
    let rows = sqlx::query(
        "SELECT m.id, m.bot_id, m.text, m.attempts, media.message_id IS NOT NULL AS has_media, \
                card.id AS card_id, card.account_id AS card_account, card.markup AS card_markup, \
                CASE WHEN c.platform = 'telegram' AND c.kind IN ('group', 'topic') THEN m.telegram_reply_to \
                     ELSE m.reply_to_platform_message_id END AS delivery_reply_to, \
                c.platform, c.external_chat_id, c.external_thread_id \
         FROM channel_messages m JOIN channels c ON c.id = m.channel_id \
         LEFT JOIN telegram_message_media media ON media.message_id=m.id \
         LEFT JOIN telegram_cards card ON card.outbound_id=m.id \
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
            "UPDATE channel_messages SET state = 'sending', updated_at = ?2
             WHERE id = ?1 AND state = 'pending'
             RETURNING (SELECT state FROM channels WHERE id=channel_messages.channel_id) AS channel_state,
                       EXISTS(SELECT 1 FROM channel_seats s WHERE s.channel_id=channel_messages.channel_id
                              AND s.bot_id=channel_messages.bot_id AND s.role IN ('lead','member')) AS can_send",
        )
        .bind(&id)
        .bind(Utc::now().to_rfc3339())
        .fetch_optional(pool)
        .await?;
        let Some(claimed) = claimed else {
            continue;
        };
        let channel_state: String = claimed.get("channel_state");
        let card_id: Option<String> = row.get("card_id");
        let result = if channel_state != "active" {
            Err(DeliveryError::Permanent(format!(
                "channel is {channel_state}"
            )))
        } else if !claimed.get::<bool, _>("can_send") {
            Err(DeliveryError::Permanent(
                "the bot no longer has a speaking seat in this channel".to_owned(),
            ))
        } else {
            let bot_id: Option<String> = row.get("bot_id");
            let platform: String = row.get("platform");
            match (bot_id, platforms.get(platform.as_str())) {
                (Some(bot_id), Some(adapter)) => {
                    let chat_id: String = row.get("external_chat_id");
                    let thread_id: String = row.get("external_thread_id");
                    let reply_to: Option<String> = row.get("delivery_reply_to");
                    async {
                        let card = if card_id.is_some() {
                            let account = row
                                .get::<String, _>("card_account")
                                .parse::<u64>()
                                .map_err(|_| {
                                    DeliveryError::Permanent(
                                        "invalid stored Telegram account".into(),
                                    )
                                })?;
                            if adapter.telegram_account_id(&bot_id) != Some(account) {
                                return Err(DeliveryError::Permanent(
                                    "the Telegram account changed before card delivery".into(),
                                ));
                            }
                            let markup: sqlx::types::Json<serde_json::Value> =
                                row.try_get("card_markup").map_err(|_| {
                                    DeliveryError::Permanent(
                                        "invalid stored Telegram keyboard".into(),
                                    )
                                })?;
                            Some((account, markup.0))
                        } else {
                            None
                        };
                        let attachment = if row.get::<bool, _>("has_media") {
                            Some(media::load(pool, &id).await.map_err(|error| {
                                DeliveryError::Transient {
                                    message: format!("could not read queued attachment: {error}"),
                                    retry_after: None,
                                }
                            })?)
                        } else {
                            None
                        };
                        match (card, attachment) {
                            (Some((account, markup)), attachment) => {
                                let (media, text) = match attachment {
                                    Some((media, caption)) => (Some(media), caption),
                                    None => (None, row.get::<String, _>("text")),
                                };
                                adapter
                                    .deliver_card(
                                        &bot_id,
                                        account,
                                        &chat_id,
                                        &thread_id,
                                        reply_to.as_deref(),
                                        &text,
                                        media,
                                        &markup,
                                    )
                                    .await
                            }
                            (None, Some((attachment, caption))) => {
                                adapter
                                    .deliver_media(
                                        &bot_id,
                                        &chat_id,
                                        &thread_id,
                                        reply_to.as_deref(),
                                        attachment,
                                        &caption,
                                    )
                                    .await
                            }
                            (None, None) => {
                                adapter
                                    .deliver(
                                        &bot_id,
                                        &chat_id,
                                        &thread_id,
                                        reply_to.as_deref(),
                                        &row.get::<String, _>("text"),
                                    )
                                    .await
                            }
                        }
                    }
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
                let mut tx = pool.begin().await?;
                if let (Some(card_id), Some(message_id)) = (&card_id, &platform_id) {
                    crate::telegram::cards::bind(&mut tx, card_id, message_id).await?;
                }
                let missing_card_id = card_id.is_some() && platform_id.is_none();
                sqlx::query(
                    "UPDATE channel_messages SET state = CASE WHEN ?4 THEN 'failed' ELSE 'sent' END, platform_message_id = ?2, error = CASE WHEN ?4 THEN 'card delivered without a message ID' ELSE NULL END, next_attempt_at = NULL, updated_at = ?3 WHERE id = ?1",
                )
                .bind(&id)
                .bind(platform_id)
                .bind(&now)
                .bind(missing_card_id)
                .execute(&mut *tx)
                .await?;
                tx.commit().await?;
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

#[cfg(test)]
mod card_tests {
    use super::*;
    use crate::channels::platform::ChannelPlatform;
    use async_trait::async_trait;
    use std::{
        collections::{HashMap, HashSet},
        sync::{
            atomic::{AtomicU64, Ordering},
            Arc, Mutex,
        },
    };

    struct Platform {
        account: AtomicU64,
        posts: Mutex<Vec<(String, serde_json::Value)>>,
    }

    #[async_trait]
    impl ChannelPlatform for Platform {
        fn id(&self) -> &'static str {
            "telegram"
        }
        fn max_message_len(&self) -> usize {
            4000
        }
        fn format_hint(&self) -> String {
            String::new()
        }
        fn telegram_account_id(&self, _: &str) -> Option<u64> {
            Some(self.account.load(Ordering::SeqCst))
        }
        async fn deliver(
            &self,
            _: &str,
            _: &str,
            _: &str,
            _: Option<&str>,
            _: &str,
        ) -> std::result::Result<Option<String>, DeliveryError> {
            panic!("card must use card delivery")
        }
        #[allow(clippy::too_many_arguments)]
        async fn deliver_card(
            &self,
            _: &str,
            _: u64,
            _: &str,
            _: &str,
            _: Option<&str>,
            text: &str,
            _: Option<crate::telegram::TelegramMedia>,
            markup: &serde_json::Value,
        ) -> std::result::Result<Option<String>, DeliveryError> {
            self.posts
                .lock()
                .unwrap()
                .push((text.into(), markup.clone()));
            Ok(Some("123".into()))
        }
        async fn resolve_bot_usernames(
            &self,
            _: &SqlitePool,
            _: &[String],
        ) -> Result<HashMap<String, String>> {
            Ok(HashMap::new())
        }
        async fn is_operator(&self, _: &SqlitePool, _: &str) -> Result<bool> {
            Ok(false)
        }
        async fn operator_user_ids(&self, _: &SqlitePool) -> Result<HashSet<String>> {
            Ok(HashSet::new())
        }
    }

    #[tokio::test]
    async fn queued_cards_bind_delivery_and_reject_a_changed_account() {
        let home = tempfile::tempdir().unwrap();
        let pool = rushdino_common::test_db::file_pool(&home.path().join("data.db"))
            .await
            .unwrap();
        let main_id = rushdino_common::bot_identity::main_id(&pool).await.unwrap();
        for sql in [
            "INSERT INTO channels(id,platform,external_chat_id,kind,state,conversation_id) VALUES ('c','telegram','-1','group','active','conv')",
            "INSERT INTO channel_seats(channel_id,bot_id,role) VALUES ('c',(SELECT id FROM bots WHERE is_main=1),'lead')",
            "INSERT INTO channel_messages(id,channel_id,direction,bot_id,text,state,created_at) VALUES ('m1','c','out',(SELECT id FROM bots WHERE is_main=1),'Choose','pending','2026-01-01'),('m2','c','out',(SELECT id FROM bots WHERE is_main=1),'Later','pending','2026-01-02')",
        ] { sqlx::query(sql).execute(&pool).await.unwrap(); }
        for (id, account, prompt) in [("m1", 42, "Choose"), ("m2", 43, "Later")] {
            let buttons =
                serde_json::from_value(serde_json::json!([[{"text":"Yes","value":"yes"}]]))
                    .unwrap();
            let card = crate::telegram::cards::Card::new(buttons, prompt).unwrap();
            let mut tx = pool.begin().await.unwrap();
            card.store(&mut tx, &main_id, account, -1, "", Some(id))
                .await
                .unwrap();
            tx.commit().await.unwrap();
        }
        let adapter = Arc::new(Platform {
            account: AtomicU64::new(42),
            posts: Mutex::new(Vec::new()),
        });
        let mut platforms = ChannelPlatformRegistry::new();
        platforms.register(adapter.clone());
        send_pending(&pool, &platforms).await.unwrap();
        {
            let posts = adapter.posts.lock().unwrap();
            assert_eq!(posts.len(), 1);
            assert_eq!(posts[0].0, "Choose");
            assert!(posts[0].1["inline_keyboard"].is_array());
        }
        let bindings: Vec<(String, Option<String>)> = sqlx::query_as(
            "SELECT outbound_id, message_id FROM telegram_cards ORDER BY outbound_id",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(
            bindings,
            [("m1".into(), Some("123".into())), ("m2".into(), None)]
        );
        let states: Vec<(String, String, Option<String>)> = sqlx::query_as("SELECT id,state,platform_message_id FROM channel_messages WHERE direction='out' ORDER BY id").fetch_all(&pool).await.unwrap();
        assert_eq!(
            states,
            [
                ("m1".into(), "sent".into(), Some("123".into())),
                ("m2".into(), "failed".into(), None)
            ]
        );
    }
}
