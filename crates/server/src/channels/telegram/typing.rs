//! Best-effort Telegram typing indicators, scoped to active work.
use std::{collections::HashMap, future::Future, sync::Weak, time::Duration};

use tokio::{task::JoinSet, time::Instant};
use tokio_util::sync::CancellationToken;

use super::TelegramManager;
use crate::runtime_state::RuntimeState;

const RENEW: Duration = Duration::from_secs(4);

pub(super) async fn send_action(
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

/// The work remains independently polled even when Telegram is slow or unavailable.
pub(super) async fn while_processing<F: Future>(
    manager: Weak<TelegramManager>,
    token: String,
    chat: i64,
    thread: Option<i64>,
    work: F,
) -> F::Output {
    tokio::pin!(work);
    let mut interval = tokio::time::interval(RENEW);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut requests = JoinSet::new();
    loop {
        tokio::select! {
            biased;
            result = &mut work => return result,
            _ = interval.tick() => { requests.spawn(send_action(manager.clone(), token.clone(), chat, thread)); }
            Some(_) = requests.join_next(), if !requests.is_empty() => {}
        }
    }
}

/// Observe actual claimed inbox receipts, including peer-to-peer channel handoffs.
/// Queued, held, duplicate and observer messages do not have an active receipt.
pub(super) async fn monitor_channels(
    manager: Weak<TelegramManager>,
    runtime: Weak<RuntimeState>,
    bot: String,
    cancel: CancellationToken,
) {
    let mut interval = tokio::time::interval(Duration::from_secs(1));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut sent = HashMap::<(i64, Option<i64>), Instant>::new();
    let mut requests = JoinSet::new();
    loop {
        tokio::select! {
            _ = cancel.cancelled() => break,
            Some(_) = requests.join_next(), if !requests.is_empty() => {},
            _ = interval.tick() => {
                let (Some(manager), Some(runtime)) = (manager.upgrade(), runtime.upgrade()) else { break };
                let Ok(Some(token)) = manager.get_bot_token(&bot) else { continue };
                let Some((account, _)) = token.split_once(':') else { continue };
                let rows = active_targets(runtime.pool().as_ref(), &bot, account).await;
                let Ok(rows) = rows else { continue };
                let active: Vec<_> = rows.into_iter().filter_map(|(chat, thread)| {
                    let chat = chat.parse::<i64>().ok()?;
                    let thread = if thread.is_empty() { None } else { Some(thread.parse::<i64>().ok()?) };
                    Some((chat, thread))
                }).collect();
                sent.retain(|target, _| active.contains(target));
                for (chat, thread) in active {
                    let target = (chat, thread);
                    if sent.get(&target).is_none_or(|at| at.elapsed() >= RENEW) {
                        sent.insert(target, Instant::now());
                        requests.spawn(send_action(std::sync::Arc::downgrade(&manager), token.clone(), chat, thread));
                    }
                }
            }
        }
    }
}

// The processing-state index and the receipt's unique agent_message_id index keep this
// proportional to currently active work, even when channel history is large.
async fn active_targets(
    pool: &sqlx::SqlitePool,
    bot: &str,
    account: &str,
) -> Result<Vec<(String, String)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT DISTINCT c.external_chat_id, c.external_thread_id \
         FROM agent_messages a INDEXED BY idx_agent_messages_state_created \
         CROSS JOIN channel_message_turns t ON t.agent_message_id=a.id \
         JOIN channel_messages m ON m.id=t.inbound_id \
         JOIN channels c ON c.id=m.channel_id \
         JOIN channel_seats s ON s.channel_id=c.id AND s.bot_id=t.bot_id \
         WHERE s.role IN ('lead', 'member') AND a.state='processing' AND t.bot_id=?1 AND c.platform='telegram' AND c.state='active' \
         UNION SELECT CAST(r.chat_id AS TEXT), '' FROM telegram_card_replies r \
         JOIN agent_messages a ON a.id=r.assignment_id AND a.state='processing' \
         JOIN bot_telegram_connections link ON link.agent_id=r.bot_id AND link.enabled=1 AND link.allowed_chat_id=r.chat_id \
         WHERE r.bot_id=?1 AND r.account_id=?2 AND r.state='pending'",
    )
    .bind(bot)
    .bind(account)
    .fetch_all(pool)
    .await
}

#[cfg(test)]
#[path = "typing_tests.rs"]
mod tests;
