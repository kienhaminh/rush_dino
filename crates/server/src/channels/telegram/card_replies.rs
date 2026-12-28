//! Durable, at-most-once delivery of paired-DM turns and card replies.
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
    pump_direct(manager, pool.as_ref(), bot, account, &token).await?;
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

// The canonical output is stored with run completion. A retry rebinds the
// same session to its recovery run before it can become deliverable.
async fn claim_direct(
    pool: &SqlitePool,
    bot: &str,
    account: u64,
) -> Result<Option<(String, i64, Option<i64>, String)>> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query("UPDATE telegram_dm_replies AS d SET state='abandoned' WHERE bot_id=?1 AND state IN ('pending','failed')
        AND (account_id<>?2 OR NOT EXISTS(SELECT 1 FROM bot_telegram_connections c JOIN bots b ON b.id=c.agent_id
            JOIN conversations v ON v.id=d.conversation_id AND v.archived_at IS NULL AND v.owner_id='local' AND v.source='telegram_dm'
            WHERE c.agent_id=d.bot_id AND c.enabled=1 AND c.allowed_chat_id=d.chat_id))")
        .bind(bot).bind(account.to_string()).execute(&mut *tx).await?;
    let row=sqlx::query("SELECT d.session_id,d.chat_id,d.thread_id,d.conversation_id,r.state,r.output_text
        FROM telegram_dm_replies d JOIN runtime_runs r ON r.id=d.run_id AND r.session_id=d.session_id AND r.conversation_id=d.conversation_id
        WHERE d.bot_id=? AND d.account_id=? AND d.state IN ('pending','failed')
          AND (r.state IN ('completed','aborted') OR d.state='failed' OR (r.state='failed' AND julianday(r.updated_at)<julianday('now','-10 minutes')))
        ORDER BY d.rowid LIMIT 1").bind(bot).bind(account.to_string()).fetch_optional(&mut *tx).await?;
    let Some(row) = row else {
        tx.commit().await?;
        return Ok(None);
    };
    let id: String = row.get("session_id");
    let chat: i64 = row.get("chat_id");
    let thread: Option<i64> = row.get("thread_id");
    let text = match row.get::<&str, _>("state") {
        "completed" => row
            .get::<Option<String>, _>("output_text")
            .unwrap_or_default(),
        "aborted" => rushdino_agent::channel_turn::NO_REPLY.into(),
        _ => "I couldn't complete that request.".into(),
    };
    let valid =
        row.get::<&str, _>("conversation_id") == super::dm_address(bot, account, chat, thread);
    sqlx::query("UPDATE telegram_dm_replies SET state=? WHERE session_id=?")
        .bind(if valid { "claimed" } else { "abandoned" })
        .bind(&id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(valid.then_some((id, chat, thread, text)))
}

async fn pump_direct(
    manager: &TelegramManager,
    pool: &SqlitePool,
    bot: &str,
    account: u64,
    token: &str,
) -> Result<()> {
    while let Some((id, chat, thread, text)) = claim_direct(pool, bot, account).await? {
        let paired: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM bots b JOIN bot_telegram_connections c ON c.agent_id=b.id
            WHERE b.id=? AND c.enabled=1 AND c.allowed_chat_id=?)",
        )
        .bind(bot)
        .bind(chat)
        .fetch_one(pool)
        .await?;
        let state = if !paired || manager.get_bot_token(bot)?.as_deref() != Some(token) {
            "abandoned"
        } else if text
            .trim()
            .eq_ignore_ascii_case(rushdino_agent::channel_turn::NO_REPLY)
        {
            "suppressed"
        } else {
            let target = super::super::client::TelegramTarget {
                chat_id: chat,
                thread_id: thread,
                reply_to: None,
            };
            let reply = if text.trim().is_empty() {
                "Done (no text reply produced)."
            } else {
                &text
            };
            match manager.send_to_classified(token, target, reply).await {
                Ok(_) => "sent",
                Err(crate::channels::DeliveryError::Transient { retry_after, .. }) => {
                    // The transport confirmed no chunk went out. Release only this claim;
                    // the next pump resolves credentials and pairing again.
                    sqlx::query("UPDATE telegram_dm_replies SET state=CASE WHEN EXISTS(
                        SELECT 1 FROM runtime_runs r WHERE r.id=telegram_dm_replies.run_id AND r.state='failed')
                        THEN 'failed' ELSE 'pending' END WHERE session_id=? AND state='claimed'")
                        .bind(id).execute(pool).await?;
                    if let Some(delay) = retry_after {
                        tokio::time::sleep(delay).await;
                    }
                    return Ok(());
                }
                Err(crate::channels::DeliveryError::Permanent(_)) => {
                    tracing::warn!(agent_id=%bot,"Telegram direct delivery refused or uncertain");
                    continue;
                }
            }
        };
        sqlx::query(
            "UPDATE telegram_dm_replies SET state=? WHERE session_id=? AND state='claimed'",
        )
        .bind(state)
        .bind(id)
        .execute(pool)
        .await?;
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
         SELECT r.assignment_id FROM telegram_card_replies r JOIN bot_messages a ON a.id=r.assignment_id \
         WHERE r.bot_id=?1 AND r.account_id=?2 AND r.state='pending' AND \
         (a.state='failed' OR (a.state='processed' AND EXISTS \
         (SELECT 1 FROM bot_messages reply WHERE reply.reply_to_message_id=a.id AND reply.to_agent='.telegram-card'))) \
         ORDER BY a.created_at, a.id LIMIT 1) AND state='pending' RETURNING assignment_id, chat_id",
    ).bind(bot).bind(account.to_string()).fetch_optional(pool).await?;
    let Some(row) = row else { return Ok(None) };
    let id: String = row.get("assignment_id");
    let chat = row.get("chat_id");
    let text: String = sqlx::query_scalar(
        "SELECT CASE WHEN a.state='failed' THEN 'Failed to reach ' || a.to_agent || ': ' || COALESCE(a.failure_reason, 'task failed') \
         ELSE (SELECT reply.content FROM bot_messages reply WHERE reply.reply_to_message_id=a.id \
               AND reply.to_agent='.telegram-card' ORDER BY reply.created_at DESC LIMIT 1) END \
         FROM bot_messages a WHERE a.id=?1",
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
