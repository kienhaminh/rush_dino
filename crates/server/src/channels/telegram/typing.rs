//! Best-effort Telegram typing indicators, shown only while visible reply text is streaming.
use std::{
    collections::{HashMap, HashSet},
    future::Future,
    sync::{Arc, Weak},
    time::Duration,
};

use rushdino_agent::engine::live_stream::LiveStreamBus;
use tokio::{sync::broadcast::error::RecvError, task::JoinSet, time::Instant};
use tokio_util::sync::CancellationToken;

use super::TelegramManager;
use crate::runtime_state::RuntimeState;

const RENEW: Duration = Duration::from_secs(4);
const MONITOR_POLL: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, PartialEq, Eq)]
struct ActiveTarget {
    chat_id: String,
    thread_id: String,
    stream_conversation_id: String,
}

struct PruneGuard {
    bus: Arc<LiveStreamBus>,
    id: String,
}

impl Drop for PruneGuard {
    fn drop(&mut self) {
        self.bus.prune_if_unused(&self.id);
    }
}

async fn send_action(
    manager: Weak<TelegramManager>,
    token: String,
    chat: i64,
    thread: Option<i64>,
) {
    let Some(manager) = manager.upgrade() else {
        return;
    };
    let base = manager.api_base.read().await.clone();
    let url = format!("{base}/bot{token}/sendChatAction");
    let mut body = serde_json::json!({"chat_id": chat, "action": "typing"});
    if let Some(thread) = thread {
        body["message_thread_id"] = thread.into();
    }
    // Never log request errors: reqwest errors can contain the URL and bot token.
    let _ = tokio::time::timeout(
        Duration::from_secs(2),
        manager.client.post(url).json(&body).send(),
    )
    .await;
}

/// Shows Telegram `typing` only while `conversation_id` is actively streaming visible reply text.
/// Thinking tokens, tool execution, queued time, and `[NO_REPLY]` turns send no indicator.
pub(super) async fn while_writing_reply<F: Future>(
    manager: Weak<TelegramManager>,
    token: String,
    chat: i64,
    thread: Option<i64>,
    live_stream: Arc<LiveStreamBus>,
    conversation_id: String,
    work: F,
) -> F::Output {
    tokio::pin!(work);
    // Declared before `rx` so `rx` drops before `prune_if_unused` checks `receiver_count() == 0`.
    let _prune = PruneGuard {
        bus: Arc::clone(&live_stream),
        id: conversation_id.clone(),
    };
    let (mut rx, initial) = live_stream.subscribe(&conversation_id);
    let mut writing = initial.is_some_and(|delta| !delta.text_delta.is_empty());
    let mut last_sent = None::<Instant>;
    let mut requests = JoinSet::new();

    if writing {
        last_sent = Some(Instant::now());
        requests.spawn(send_action(manager.clone(), token.clone(), chat, thread));
    }

    loop {
        let renew_sleep = async {
            if writing {
                let deadline = last_sent.map_or_else(Instant::now, |at| at + RENEW);
                tokio::time::sleep_until(deadline).await;
            } else {
                std::future::pending::<()>().await;
            }
        };
        tokio::select! {
            biased;
            result = &mut work => return result,
            Some(_) = requests.join_next(), if !requests.is_empty() => {}
            ev = rx.recv() => {
                match ev {
                    Ok(delta) => {
                        if delta.reset {
                            writing = !delta.text_delta.is_empty();
                        } else if !delta.text_delta.is_empty() {
                            writing = true;
                        }
                    }
                    Err(RecvError::Lagged(_)) => {
                        writing = live_stream.is_writing_text(&conversation_id);
                    }
                    Err(RecvError::Closed) => {
                        writing = false;
                    }
                }
                if writing && last_sent.is_none_or(|at| at.elapsed() >= RENEW) {
                    last_sent = Some(Instant::now());
                    requests.spawn(send_action(manager.clone(), token.clone(), chat, thread));
                }
            }
            _ = renew_sleep => {
                if live_stream.is_writing_text(&conversation_id) {
                    last_sent = Some(Instant::now());
                    requests.spawn(send_action(manager.clone(), token.clone(), chat, thread));
                } else {
                    writing = false;
                }
            }
        }
    }
}

/// Observe actual claimed inbox receipts, including peer-to-peer channel handoffs, and emit
/// `typing` only while their corresponding `LiveStreamBus` conversation is streaming reply text.
pub(super) async fn monitor_channels(
    manager: Weak<TelegramManager>,
    runtime: Weak<RuntimeState>,
    bot: String,
    cancel: CancellationToken,
) {
    let writing_notify = runtime
        .upgrade()
        .map(|rt| rt.live_stream_bus().writing_notify());
    let mut interval = tokio::time::interval(MONITOR_POLL);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut sent = HashMap::<(i64, Option<i64>), Instant>::new();
    let mut requests = JoinSet::new();
    loop {
        let notified = async {
            match writing_notify.as_ref() {
                Some(notify) => notify.notified().await,
                None => std::future::pending::<()>().await,
            }
        };
        tokio::select! {
            _ = cancel.cancelled() => break,
            Some(_) = requests.join_next(), if !requests.is_empty() => {}
            _ = notified => {
                if !poll_and_send(&manager, &runtime, &bot, &mut sent, &mut requests).await {
                    break;
                }
            }
            _ = interval.tick() => {
                if !poll_and_send(&manager, &runtime, &bot, &mut sent, &mut requests).await {
                    break;
                }
            }
        }
    }
}

async fn poll_and_send(
    manager: &Weak<TelegramManager>,
    runtime: &Weak<RuntimeState>,
    bot: &str,
    sent: &mut HashMap<(i64, Option<i64>), Instant>,
    requests: &mut JoinSet<()>,
) -> bool {
    let (Some(manager), Some(runtime)) = (manager.upgrade(), runtime.upgrade()) else {
        return false;
    };
    let bus = runtime.live_stream_bus();
    if !bus.has_writing_text() {
        sent.clear();
        return true;
    }
    let Ok(Some(token)) = manager.get_bot_token(bot) else {
        return true;
    };
    let Some((account, _)) = token.split_once(':') else {
        return true;
    };
    let Ok(rows) = active_targets(runtime.pool().as_ref(), bot, account).await else {
        return true;
    };
    let active: HashSet<(i64, Option<i64>)> = rows
        .into_iter()
        .filter(|target| bus.is_writing_text(&target.stream_conversation_id))
        .filter_map(|target| {
            let chat = target.chat_id.parse::<i64>().ok()?;
            let thread = if target.thread_id.is_empty() {
                None
            } else {
                Some(target.thread_id.parse::<i64>().ok()?)
            };
            Some((chat, thread))
        })
        .collect();
    sent.retain(|target, _| active.contains(target));
    for (chat, thread) in active {
        let target = (chat, thread);
        if sent.get(&target).is_none_or(|at| at.elapsed() >= RENEW) {
            sent.insert(target, Instant::now());
            requests.spawn(send_action(
                Arc::downgrade(&manager),
                token.clone(),
                chat,
                thread,
            ));
        }
    }
    true
}

// The processing-state index and the receipt's unique agent_message_id index keep this
// proportional to currently active work, even when channel history is large.
async fn active_targets(
    pool: &sqlx::SqlitePool,
    bot: &str,
    account: &str,
) -> Result<Vec<ActiveTarget>, sqlx::Error> {
    let rows: Vec<(String, String, i64, String, Option<String>, String)> = sqlx::query_as(
        "SELECT DISTINCT c.external_chat_id, c.external_thread_id, \
                b.is_main, a.queue_key, a.root_chat_conversation_id, c.conversation_id \
         FROM agent_messages a INDEXED BY idx_agent_messages_state_created \
         CROSS JOIN channel_message_turns t ON t.agent_message_id=a.id \
         JOIN bots b ON b.id=t.bot_id \
         JOIN channel_messages m ON m.id=t.inbound_id \
         JOIN channels c ON c.id=m.channel_id \
         JOIN channel_seats s ON s.channel_id=c.id AND s.bot_id=t.bot_id \
         WHERE s.role IN ('lead', 'member') AND a.state='processing' AND t.bot_id=?1 AND c.platform='telegram' AND c.state='active' \
         UNION \
         SELECT CAST(r.chat_id AS TEXT), '', \
                b.is_main, a.queue_key, a.root_chat_conversation_id, 'desktop' \
         FROM telegram_card_replies r \
         JOIN agent_messages a ON a.id=r.assignment_id AND a.state='processing' \
         JOIN bots b ON b.id=r.bot_id \
         JOIN bot_telegram_connections link ON link.agent_id=r.bot_id AND link.enabled=1 AND link.allowed_chat_id=r.chat_id \
         WHERE r.bot_id=?1 AND r.account_id=?2 AND r.state='pending'",
    )
    .bind(bot)
    .bind(account)
    .fetch_all(pool)
    .await?;

    Ok(rows
        .into_iter()
        .map(
            |(chat_id, thread_id, is_main, queue_key, root_conv, fallback_conv)| {
                let stream_conversation_id = if is_main != 0 {
                    root_conv
                        .filter(|id| !id.trim().is_empty())
                        .unwrap_or(fallback_conv)
                } else {
                    rushdino_agent::agent_message_store::inbox_conversation_id(bot, &queue_key)
                };
                ActiveTarget {
                    chat_id,
                    thread_id,
                    stream_conversation_id,
                }
            },
        )
        .collect())
}

#[cfg(test)]
#[path = "typing_tests.rs"]
mod tests;
