//! Durable, at-most-once delivery of paired-DM card replies.
use super::{fetch_connection_row, TelegramManager};
use crate::runtime_state::RuntimeState;
use rushdino_common::Result;
use sqlx::{Row, SqlitePool};
use std::{sync::Weak, time::Duration};
use tokio_util::sync::CancellationToken;

pub(super) async fn run(
    manager: Weak<TelegramManager>,
    runtime: Weak<RuntimeState>,
    bot: String,
    cancel: CancellationToken,
) {
    loop {
        let (Some(manager), Some(runtime)) = (manager.upgrade(), runtime.upgrade()) else {
            return;
        };
        let notify = runtime
            .engine_opt()
            .map(|engine| engine.telegram_card_reply_notify())
            .unwrap_or_else(|| std::sync::Arc::new(tokio::sync::Notify::new()));
        let notified = notify.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if let Err(error) = pump(&manager, &runtime, &bot).await {
            tracing::warn!(agent_id = %bot, %error, "Telegram card reply recovery failed");
        }
        drop(manager);
        drop(runtime);
        tokio::select! {
            _ = cancel.cancelled() => return,
            _ = notified.as_mut() => {},
            _ = tokio::time::sleep(Duration::from_secs(10)) => {}
        }
    }
}

async fn pump(manager: &TelegramManager, runtime: &RuntimeState, bot: &str) -> Result<()> {
    let Some(token) = manager.get_bot_token(bot)? else {
        return Ok(());
    };
    let Some(account) = token
        .split_once(':')
        .and_then(|(id, _)| id.parse::<u64>().ok())
    else {
        return Ok(());
    };
    let pool = runtime.pool();
    while let Some((id, chat, text)) = claim(pool.as_ref(), bot, account).await? {
        let Some(row) = fetch_connection_row(pool.as_ref(), bot).await? else {
            continue;
        };
        if !row.enabled
            || row.allowed_chat_id != Some(chat)
            || !matches!(manager.get_bot_token(bot), Ok(Some(ref current)) if current == &token)
        {
            finish(pool.as_ref(), &id, "abandoned").await?;
            continue;
        }
        if text
            .trim()
            .eq_ignore_ascii_case(rushdino_agent::channel_turn::NO_REPLY)
        {
            finish(pool.as_ref(), &id, "suppressed").await?;
            continue;
        }
        let reply = if text.trim().is_empty() {
            "Done (no text reply produced)."
        } else {
            &text
        };
        // The claim is permanent before network IO: a timeout, crash or partial
        // chunked send is uncertain and must not cause a second delivery.
        match manager.send_text_chunks(&token, chat, reply).await {
            Ok(()) => finish(pool.as_ref(), &id, "sent").await?,
            Err(_) => {
                tracing::warn!(agent_id = %bot, "Telegram card reply delivery uncertain")
            }
        }
    }
    Ok(())
}

async fn claim(
    pool: &SqlitePool,
    bot: &str,
    account: u64,
) -> Result<Option<(String, i64, String)>> {
    let row = sqlx::query(
        "UPDATE telegram_card_replies SET state='claimed' WHERE assignment_id = (\
         SELECT r.assignment_id FROM telegram_card_replies r JOIN agent_messages a ON a.id=r.assignment_id \
         WHERE r.bot_id=?1 AND r.account_id=?2 AND r.state='pending' AND \
         (a.state='failed' OR (a.state='processed' AND EXISTS \
         (SELECT 1 FROM agent_messages reply WHERE reply.reply_to_message_id=a.id AND reply.to_agent='.telegram-card'))) \
         ORDER BY a.created_at, a.id LIMIT 1) AND state='pending' RETURNING assignment_id, chat_id",
    ).bind(bot).bind(account.to_string()).fetch_optional(pool).await?;
    let Some(row) = row else { return Ok(None) };
    let id: String = row.get("assignment_id");
    let chat = row.get("chat_id");
    let text: String = sqlx::query_scalar(
        "SELECT CASE WHEN a.state='failed' THEN 'Failed to reach ' || a.to_agent || ': ' || COALESCE(a.failure_reason, 'task failed') \
         ELSE (SELECT reply.content FROM agent_messages reply WHERE reply.reply_to_message_id=a.id \
               AND reply.to_agent='.telegram-card' ORDER BY reply.created_at DESC LIMIT 1) END \
         FROM agent_messages a WHERE a.id=?1",
    ).bind(&id).fetch_one(pool).await?;
    Ok(Some((id, chat, text)))
}

async fn finish(pool: &SqlitePool, id: &str, state: &str) -> Result<()> {
    sqlx::query(
        "UPDATE telegram_card_replies SET state=?2 WHERE assignment_id=?1 AND state='claimed'",
    )
    .bind(id)
    .bind(state)
    .execute(pool)
    .await?;
    Ok(())
}

#[cfg(test)]
#[path = "card_replies_tests.rs"]
mod tests;
