use chrono::{Duration, Utc};
use sqlx::SqlitePool;
use uuid::Uuid;

use rushdino_common::{AppError, Result};

use super::client::TelegramMessage;

#[derive(Debug, Clone)]
pub(super) struct InboxRecord {
    pub bot_id: i64,
    pub update_id: i64,
    pub chat_id: i64,
    pub user_id: i64,
    pub chat_type: Option<String>,
    pub chat_title: Option<String>,
    pub message_id: Option<i64>,
    pub message_date: Option<i64>,
    pub message_thread_id: Option<i64>,
    pub author_display_name: Option<String>,
    pub author_username: Option<String>,
    pub author_is_bot: bool,
    pub reply_to_message_id: Option<i64>,
    pub reply_to_author_id: Option<i64>,
    pub reply_to_author_display_name: Option<String>,
    pub reply_to_author_username: Option<String>,
    pub reply_to_text: Option<String>,
    pub direct_addressed: bool,
    pub text: String,
    pub state: String,
    pub run_id: Option<String>,
}

impl InboxRecord {
    pub fn is_group(&self) -> bool {
        matches!(self.chat_type.as_deref(), Some("group" | "supergroup"))
    }

    pub fn group_topic_key(&self) -> Option<(i64, i64, i64)> {
        self.is_group().then_some((
            self.bot_id,
            self.chat_id,
            self.message_thread_id.unwrap_or_default(),
        ))
    }
}

#[derive(Debug, Clone)]
pub(super) struct OutboxRecord {
    pub id: String,
    pub delivery_transport: Option<String>,
    pub mtproto_random_id: Option<i64>,
    pub bot_id: i64,
    pub chat_id: i64,
    pub user_id: i64,
    pub text: String,
    pub kind: String,
    pub message_thread_id: Option<i64>,
    pub reply_to_message_id: Option<i64>,
    pub is_group: bool,
    pub attempts: i64,
    pub next_attempt_at: String,
}

pub(super) struct OutboxEntry<'a> {
    pub bot_id: i64,
    pub chat_id: i64,
    pub user_id: i64,
    pub update_id: i64,
    pub kind: &'a str,
    pub text: &'a str,
    pub message_thread_id: Option<i64>,
    pub reply_to_message_id: Option<i64>,
    pub proactive: bool,
}

#[derive(Debug, Clone)]
pub struct TelegramRuntimeStatus {
    pub state: String,
    pub bot_id: Option<i64>,
    pub bot_username: Option<String>,
    pub token_fingerprint: Option<String>,
    pub last_error: Option<String>,
}

pub(super) async fn set_status(
    pool: &SqlitePool,
    state: &str,
    bot_id: Option<i64>,
    username: Option<&str>,
    token_fingerprint: Option<&str>,
    last_error: Option<&str>,
) -> Result<()> {
    sqlx::query(
        "UPDATE telegram_runtime_status SET state = ?1, bot_id = ?2, bot_username = ?3, \
         token_fingerprint = ?4, last_error = ?5, updated_at = ?6 WHERE id = 1",
    )
    .bind(state)
    .bind(bot_id)
    .bind(username)
    .bind(token_fingerprint)
    .bind(last_error)
    .bind(Utc::now().to_rfc3339())
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn get_runtime_status(pool: &SqlitePool) -> Result<TelegramRuntimeStatus> {
    let row = sqlx::query_as::<
        _,
        (
            String,
            Option<i64>,
            Option<String>,
            Option<String>,
            Option<String>,
        ),
    >(
        "SELECT state, bot_id, bot_username, token_fingerprint, last_error \
         FROM telegram_runtime_status WHERE id = 1",
    )
    .fetch_one(pool)
    .await?;
    Ok(TelegramRuntimeStatus {
        state: row.0,
        bot_id: row.1,
        bot_username: row.2,
        token_fingerprint: row.3,
        last_error: row.4,
    })
}

pub(super) async fn next_update_offset(pool: &SqlitePool, bot_id: i64) -> Result<i64> {
    Ok(
        sqlx::query_scalar("SELECT next_update_offset FROM telegram_bot_state WHERE bot_id = ?1")
            .bind(bot_id)
            .fetch_optional(pool)
            .await?
            .unwrap_or(0),
    )
}

pub(super) async fn upsert_bot_identity(
    pool: &SqlitePool,
    bot_id: i64,
    username: &str,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO telegram_bot_state (bot_id, username, next_update_offset, updated_at) \
         VALUES (?1, ?2, 0, ?3) ON CONFLICT(bot_id) DO UPDATE SET username=excluded.username, \
         updated_at=excluded.updated_at",
    )
    .bind(bot_id)
    .bind(username)
    .bind(Utc::now().to_rfc3339())
    .execute(pool)
    .await?;
    Ok(())
}

pub(super) async fn ingest_update(
    pool: &SqlitePool,
    bot_id: i64,
    update_id: i64,
    message: Option<&TelegramMessage>,
    accepted: bool,
    direct_addressed: bool,
) -> Result<()> {
    let (chat_id, user_id, message_id, text) = match message {
        Some(message) => (
            Some(message.chat.id),
            message.from.as_ref().map(|user| user.id),
            Some(message.message_id),
            if accepted { message.text.clone() } else { None },
        ),
        None => (None, None, None, None),
    };
    let accepted_message = accepted.then_some(message).flatten();
    let chat_type = accepted_message.map(|message| message.chat.kind.as_str());
    let chat_title = accepted_message.and_then(|message| message.chat.title.as_deref());
    let message_date = accepted_message.and_then(|message| message.date);
    let message_thread_id = accepted_message.and_then(|message| message.message_thread_id);
    let author_display_name = accepted_message.and_then(|message| {
        message.from.as_ref().map(|author| {
            [author.first_name.as_deref(), author.last_name.as_deref()]
                .into_iter()
                .flatten()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" ")
        })
    });
    let author_username = accepted_message
        .and_then(|message| message.from.as_ref())
        .and_then(|author| author.username.as_deref());
    let reply = accepted_message.and_then(|message| message.reply_to_message.as_deref());
    let reply_to_message_id = reply.map(|message| message.message_id);
    let reply_to_author_id = reply
        .and_then(|message| message.from.as_ref())
        .map(|author| author.id);
    let reply_to_author_display_name = reply.and_then(|message| {
        message.from.as_ref().map(|author| {
            [author.first_name.as_deref(), author.last_name.as_deref()]
                .into_iter()
                .flatten()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" ")
        })
    });
    let reply_to_author_username = reply
        .and_then(|message| message.from.as_ref())
        .and_then(|author| author.username.as_deref());
    let reply_to_text = reply.and_then(|message| message.text.as_deref());
    let entities_json =
        accepted_message.and_then(|message| serde_json::to_string(&message.entities).ok());
    let state = if accepted { "received" } else { "ignored" };
    let now = Utc::now().to_rfc3339();
    let mut tx = pool.begin().await?;
    sqlx::query(
        "INSERT OR IGNORE INTO telegram_updates \
         (bot_id, update_id, chat_id, user_id, message_id, text, state, created_at, updated_at, \
          chat_type, chat_title, message_date, message_thread_id, author_display_name, \
          author_username, reply_to_message_id, reply_to_author_id, \
          reply_to_author_display_name, reply_to_author_username, reply_to_text, entities_json, \
          direct_addressed, author_is_bot) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, \
                 ?16, ?17, ?18, ?19, ?20, ?21, ?22)",
    )
    .bind(bot_id)
    .bind(update_id)
    .bind(chat_id)
    .bind(user_id)
    .bind(message_id)
    .bind(text)
    .bind(state)
    .bind(&now)
    .bind(chat_type)
    .bind(chat_title)
    .bind(message_date)
    .bind(message_thread_id)
    .bind(author_display_name)
    .bind(author_username)
    .bind(reply_to_message_id)
    .bind(reply_to_author_id)
    .bind(reply_to_author_display_name)
    .bind(reply_to_author_username)
    .bind(reply_to_text)
    .bind(entities_json)
    .bind(accepted && direct_addressed)
    .bind(
        accepted_message
            .and_then(|message| message.from.as_ref())
            .is_some_and(|author| author.is_bot),
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE telegram_bot_state SET next_update_offset = MAX(next_update_offset, ?2), \
         updated_at = ?3 WHERE bot_id = ?1",
    )
    .bind(bot_id)
    .bind(update_id.saturating_add(1))
    .bind(now)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

pub(super) async fn inbox_to_process(pool: &SqlitePool, bot_id: i64) -> Result<Vec<InboxRecord>> {
    let rows = sqlx::query_as::<_, InboxRow>(
        "SELECT bot_id, update_id, chat_id, user_id, chat_type, chat_title, message_id, \
         message_date, message_thread_id, author_display_name, author_username, \
         reply_to_message_id, reply_to_author_id, reply_to_author_display_name, \
         reply_to_author_username, reply_to_text, direct_addressed, text, state, run_id, author_is_bot \
         FROM telegram_updates WHERE bot_id = ?1 AND state IN ('received','observing','dispatching','running') \
         ORDER BY update_id LIMIT 50",
    )
    .bind(bot_id)
    .fetch_all(pool)
    .await?;

    rows.into_iter()
        .map(|row| {
            Ok(InboxRecord {
                bot_id: row.bot_id,
                update_id: row.update_id,
                chat_id: row.chat_id.ok_or_else(|| {
                    AppError::Validation("Telegram inbox row has no chat ID".to_owned())
                })?,
                user_id: row.user_id.ok_or_else(|| {
                    AppError::Validation("Telegram inbox row has no user ID".to_owned())
                })?,
                chat_type: row.chat_type,
                chat_title: row.chat_title,
                message_id: row.message_id,
                message_date: row.message_date,
                message_thread_id: row.message_thread_id,
                author_display_name: row.author_display_name,
                author_username: row.author_username,
                author_is_bot: row.author_is_bot != 0,
                reply_to_message_id: row.reply_to_message_id,
                reply_to_author_id: row.reply_to_author_id,
                reply_to_author_display_name: row.reply_to_author_display_name,
                reply_to_author_username: row.reply_to_author_username,
                reply_to_text: row.reply_to_text,
                direct_addressed: row.direct_addressed != 0,
                text: row.text.unwrap_or_default(),
                state: row.state,
                run_id: row.run_id,
            })
        })
        .collect()
}

#[derive(sqlx::FromRow)]
struct InboxRow {
    bot_id: i64,
    update_id: i64,
    chat_id: Option<i64>,
    user_id: Option<i64>,
    chat_type: Option<String>,
    chat_title: Option<String>,
    message_id: Option<i64>,
    message_date: Option<i64>,
    message_thread_id: Option<i64>,
    author_display_name: Option<String>,
    author_username: Option<String>,
    author_is_bot: i64,
    reply_to_message_id: Option<i64>,
    reply_to_author_id: Option<i64>,
    reply_to_author_display_name: Option<String>,
    reply_to_author_username: Option<String>,
    reply_to_text: Option<String>,
    direct_addressed: i64,
    text: Option<String>,
    state: String,
    run_id: Option<String>,
}

pub(super) async fn find_binding(
    pool: &SqlitePool,
    bot_id: i64,
    chat_id: i64,
) -> Result<Option<(i64, String)>> {
    Ok(sqlx::query_as(
        "SELECT user_id, conversation_id FROM telegram_chat_bindings \
         WHERE bot_id = ?1 AND chat_id = ?2",
    )
    .bind(bot_id)
    .bind(chat_id)
    .fetch_optional(pool)
    .await?)
}

pub(super) async fn insert_binding(
    pool: &SqlitePool,
    bot_id: i64,
    chat_id: i64,
    user_id: i64,
    conversation_id: &str,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO telegram_chat_bindings \
         (bot_id, chat_id, user_id, conversation_id, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
    )
    .bind(bot_id)
    .bind(chat_id)
    .bind(user_id)
    .bind(conversation_id)
    .bind(Utc::now().to_rfc3339())
    .execute(pool)
    .await?;
    Ok(())
}

pub(super) async fn find_group_binding(
    pool: &SqlitePool,
    bot_id: i64,
    chat_id: i64,
    thread_id: i64,
) -> Result<Option<(String, String)>> {
    Ok(sqlx::query_as(
        "SELECT conversation_id, title FROM telegram_group_bindings \
         WHERE bot_id=?1 AND chat_id=?2 AND thread_id=?3",
    )
    .bind(bot_id)
    .bind(chat_id)
    .bind(thread_id)
    .fetch_optional(pool)
    .await?)
}

pub(super) async fn insert_group_binding(
    pool: &SqlitePool,
    bot_id: i64,
    chat_id: i64,
    thread_id: i64,
    conversation_id: &str,
    title: &str,
) -> Result<String> {
    sqlx::query(
        "INSERT OR IGNORE INTO telegram_group_bindings \
         (bot_id,chat_id,thread_id,conversation_id,title,created_at) \
         VALUES (?1,?2,?3,?4,?5,?6)",
    )
    .bind(bot_id)
    .bind(chat_id)
    .bind(thread_id)
    .bind(conversation_id)
    .bind(title)
    .bind(Utc::now().to_rfc3339())
    .execute(pool)
    .await?;
    let (conversation_id, _) = find_group_binding(pool, bot_id, chat_id, thread_id)
        .await?
        .ok_or_else(|| AppError::Validation("Telegram group binding was not saved".to_owned()))?;
    Ok(conversation_id)
}

pub(super) async fn group_cooldown_active(
    pool: &SqlitePool,
    bot_id: i64,
    chat_id: i64,
    thread_id: i64,
    cooldown_secs: u64,
) -> Result<bool> {
    let pending_proactive: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM telegram_outbox \
         WHERE bot_id=?1 AND chat_id=?2 AND is_proactive=1 \
           AND COALESCE(message_thread_id,0)=?3 \
           AND (state IN ('pending','sending') OR (state='uncertain' AND julianday(updated_at)>julianday('now')-CAST(?4 AS REAL)/86400)))",
    )
    .bind(bot_id)
    .bind(chat_id)
    .bind(thread_id)
    .bind(cooldown_secs.min(i64::MAX as u64) as i64)
    .fetch_one(pool)
    .await?;
    if pending_proactive {
        return Ok(true);
    }
    let last_proactive_at: Option<String> = sqlx::query_scalar(
        "SELECT last_proactive_at FROM telegram_group_bindings \
         WHERE bot_id=?1 AND chat_id=?2 AND thread_id=?3",
    )
    .bind(bot_id)
    .bind(chat_id)
    .bind(thread_id)
    .fetch_optional(pool)
    .await?
    .flatten();
    let Some(last_proactive_at) = last_proactive_at else {
        return Ok(false);
    };
    let Ok(last_proactive_at) = chrono::DateTime::parse_from_rfc3339(&last_proactive_at) else {
        return Ok(false);
    };
    Ok(Utc::now() - last_proactive_at.with_timezone(&Utc)
        < Duration::seconds(cooldown_secs.min(i64::MAX as u64) as i64))
}

/// Count admitted bot runs since the last processed human message in this topic.
pub(super) async fn group_bot_limit_reached(
    pool: &SqlitePool,
    update: &InboxRecord,
) -> Result<bool> {
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM telegram_updates u \
         WHERE u.bot_id=?1 AND u.chat_id=?2 AND COALESCE(u.message_thread_id,0)=?3 \
           AND u.update_id<?4 AND u.author_is_bot=1 AND u.dispatched_at IS NOT NULL \
           AND u.update_id>COALESCE((SELECT MAX(h.update_id) FROM telegram_updates h \
             WHERE h.bot_id=?1 AND h.chat_id=?2 AND COALESCE(h.message_thread_id,0)=?3 \
               AND h.update_id<?4 AND h.author_is_bot=0 \
               AND h.state IN ('observing','dispatching','running','completed') \
               AND COALESCE(h.response_reason,'')<>'filtered'), -1)",
    )
    .bind(update.bot_id)
    .bind(update.chat_id)
    .bind(update.message_thread_id.unwrap_or_default())
    .bind(update.update_id)
    .fetch_one(pool)
    .await?;
    Ok(count >= 8)
}

/// The stored state of one inbox update.
pub(super) struct UpdateReceipt<'a> {
    pool: &'a SqlitePool,
    bot_id: i64,
    update_id: i64,
}

impl<'a> UpdateReceipt<'a> {
    pub fn new(pool: &'a SqlitePool, update: &InboxRecord) -> Self {
        Self {
            pool,
            bot_id: update.bot_id,
            update_id: update.update_id,
        }
    }

    pub async fn dispatching(&self, conversation_id: &str, response_reason: &str) -> Result<()> {
        sqlx::query(
            "UPDATE telegram_updates SET state='dispatching', conversation_id=?3, updated_at=?4, \
             dispatched_at=?4, response_reason=?5 \
             WHERE bot_id=?1 AND update_id=?2 AND state='received'",
        )
        .bind(self.bot_id)
        .bind(self.update_id)
        .bind(conversation_id)
        .bind(Utc::now().to_rfc3339())
        .bind(response_reason)
        .execute(self.pool)
        .await?;
        Ok(())
    }

    pub async fn observing(
        &self,
        conversation_id: &str,
        response_reason: Option<&str>,
    ) -> Result<()> {
        sqlx::query(
            "UPDATE telegram_updates SET state='observing', conversation_id=?3, updated_at=?4, \
             response_reason=COALESCE(response_reason, ?5) \
             WHERE bot_id=?1 AND update_id=?2 AND state IN ('received','observing')",
        )
        .bind(self.bot_id)
        .bind(self.update_id)
        .bind(conversation_id)
        .bind(Utc::now().to_rfc3339())
        .bind(response_reason)
        .execute(self.pool)
        .await?;
        Ok(())
    }

    pub async fn running(&self, run_id: &str) -> Result<()> {
        sqlx::query(
            "UPDATE telegram_updates SET state='running', run_id=?3, updated_at=?4 \
             WHERE bot_id=?1 AND update_id=?2 AND state='dispatching'",
        )
        .bind(self.bot_id)
        .bind(self.update_id)
        .bind(run_id)
        .bind(Utc::now().to_rfc3339())
        .execute(self.pool)
        .await?;
        Ok(())
    }

    pub async fn finish(&self, state: &str) -> Result<()> {
        self.finish_with_reason(state, None).await
    }

    pub async fn finish_with_reason(
        &self,
        state: &str,
        response_reason: Option<&str>,
    ) -> Result<()> {
        sqlx::query(
            "UPDATE telegram_updates SET state=?3, updated_at=?4, completed_at=?4, \
             response_reason=COALESCE(?5, response_reason) \
             WHERE bot_id=?1 AND update_id=?2 AND state<>?3",
        )
        .bind(self.bot_id)
        .bind(self.update_id)
        .bind(state)
        .bind(Utc::now().to_rfc3339())
        .bind(response_reason)
        .execute(self.pool)
        .await?;
        Ok(())
    }
}

pub(super) async fn enqueue_text(pool: &SqlitePool, entry: OutboxEntry<'_>) -> Result<()> {
    let now = Utc::now();
    let mut tx = pool.begin().await?;
    for (chunk_index, chunk) in split_telegram_text(entry.text).into_iter().enumerate() {
        sqlx::query(
            "INSERT OR IGNORE INTO telegram_outbox \
             (id,bot_id,chat_id,user_id,update_id,kind,chunk_index,text,state,attempts, \
              next_attempt_at,created_at,updated_at,message_thread_id,reply_to_message_id, \
              is_proactive) \
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,'pending',0,?9,?9,?9,?10,?11,?12)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(entry.bot_id)
        .bind(entry.chat_id)
        .bind(entry.user_id)
        .bind(entry.update_id)
        .bind(entry.kind)
        .bind(chunk_index as i64)
        .bind(chunk)
        .bind(now.to_rfc3339())
        .bind(entry.message_thread_id)
        .bind(entry.reply_to_message_id)
        .bind(entry.proactive)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
pub(super) async fn list_pending_outbox(
    pool: &SqlitePool,
    bot_id: i64,
) -> Result<Vec<OutboxRecord>> {
    list_pending_outbox_for_transport(pool, bot_id, "bot_api").await
}

pub(super) async fn list_pending_outbox_for_transport(
    pool: &SqlitePool,
    bot_id: i64,
    transport: &str,
) -> Result<Vec<OutboxRecord>> {
    if !matches!(transport, "bot_api" | "mtproto") {
        return Err(rushdino_common::AppError::Validation(
            "Unknown Telegram delivery transport".into(),
        ));
    }
    let rows = sqlx::query_as::<
        _,
        (
            String,
            i64,
            i64,
            i64,
            String,
            Option<i64>,
            Option<i64>,
            i64,
            i64,
            String,
            String,
            Option<String>,
            Option<i64>,
        ),
    >(
        "WITH ready AS (SELECT current.* FROM telegram_outbox current \
         WHERE current.state='pending' AND current.bot_id=?1 AND (current.delivery_transport IS NULL OR current.delivery_transport=?2) AND NOT EXISTS ( \
           SELECT 1 FROM telegram_outbox earlier WHERE (earlier.state IN ('uncertain','sending') OR (earlier.state='pending' AND earlier.delivery_transport IS NOT NULL AND earlier.delivery_transport<>?2)) \
             AND earlier.bot_id=current.bot_id AND earlier.chat_id=current.chat_id \
             AND COALESCE(earlier.message_thread_id,0)=COALESCE(current.message_thread_id,0) \
             AND earlier.kind=current.kind AND earlier.update_id IS current.update_id \
             AND earlier.sequence<current.sequence)) \
         SELECT current.id,current.bot_id,current.chat_id,current.user_id, \
         current.text,current.message_thread_id,current.reply_to_message_id, \
         current.chat_id < 0,current.attempts,current.next_attempt_at,current.kind,current.delivery_transport,current.mtproto_random_id FROM ready current \
         WHERE NOT EXISTS (SELECT 1 FROM ready earlier \
             WHERE earlier.bot_id=current.bot_id AND earlier.chat_id=current.chat_id \
             AND COALESCE(earlier.message_thread_id,0)=COALESCE(current.message_thread_id,0) \
             AND earlier.sequence<current.sequence) \
         ORDER BY current.sequence LIMIT 50",
    )
    .bind(bot_id)
    .bind(transport)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| OutboxRecord {
            id: row.0,
            delivery_transport: row.11,
            mtproto_random_id: row.12,
            bot_id: row.1,
            chat_id: row.2,
            user_id: row.3,
            text: row.4,
            message_thread_id: row.5,
            reply_to_message_id: row.6,
            is_group: row.7 != 0,
            attempts: row.8,
            next_attempt_at: row.9,
            kind: row.10,
        })
        .collect())
}

pub(super) async fn cancel_outbox(pool: &SqlitePool, id: &str, reason: &str) -> Result<()> {
    sqlx::query(
        "UPDATE telegram_outbox SET state='cancelled', last_error=?2, updated_at=?3 WHERE id=?1 AND state='pending'",
    )
    .bind(id)
    .bind(reason)
    .bind(Utc::now().to_rfc3339())
    .execute(pool)
    .await?;
    Ok(())
}

pub(super) const UNCONFIRMED_DELIVERY: &str = "Telegram delivery could not be confirmed. Automatic resend is stopped to avoid duplicates; check Telegram or view the reply in RushDino.";

/// Commit before HTTP; a crash must never turn a potentially delivered chunk back into pending.
pub(super) async fn claim_outbox(
    pool: &SqlitePool,
    id: &str,
    expected_attempts: i64,
) -> Result<bool> {
    let now = Utc::now().to_rfc3339();
    Ok(sqlx::query("UPDATE telegram_outbox SET state='uncertain',delivery_transport='bot_api',attempts=attempts+1,last_error=?1,updated_at=?2 WHERE id=?3 AND state='pending' AND (delivery_transport IS NULL OR delivery_transport='bot_api') AND attempts=?4 AND julianday(next_attempt_at)<=julianday(?2)")
        .bind(UNCONFIRMED_DELIVERY).bind(now).bind(id).bind(expected_attempts).execute(pool).await?.rows_affected()==1)
}

/// Claim an MTProto chunk and preserve its random ID across every retry.
pub(super) async fn claim_mtproto_outbox(
    pool: &SqlitePool,
    id: &str,
    expected_attempts: i64,
) -> Result<Option<i64>> {
    let bytes = *uuid::Uuid::new_v4().as_bytes();
    let mut candidate = i64::from_le_bytes(bytes[..8].try_into().expect("eight UUID bytes"));
    if candidate == 0 {
        candidate = 1;
    }
    let now = Utc::now().to_rfc3339();
    Ok(sqlx::query_scalar("UPDATE telegram_outbox SET state='sending',delivery_transport='mtproto',mtproto_random_id=COALESCE(mtproto_random_id,?),attempts=attempts+1,last_error=NULL,updated_at=? WHERE id=? AND state='pending' AND (delivery_transport IS NULL OR delivery_transport='mtproto') AND attempts=? AND julianday(next_attempt_at)<=julianday(?) RETURNING mtproto_random_id")
        .bind(candidate).bind(&now).bind(id).bind(expected_attempts).bind(&now).fetch_optional(pool).await?)
}

/// On gateway startup, retry in-flight MTProto work with its original random ID.
pub(super) async fn recover_mtproto_outbox(pool: &SqlitePool) -> Result<()> {
    sqlx::query("UPDATE telegram_outbox SET state='pending',next_attempt_at=?,updated_at=? WHERE state='sending' AND delivery_transport='mtproto' AND mtproto_random_id IS NOT NULL")
        .bind(Utc::now().to_rfc3339()).bind(Utc::now().to_rfc3339()).execute(pool).await?;
    Ok(())
}

pub(super) async fn mark_outbox_sent(pool: &SqlitePool, id: &str) -> Result<()> {
    let mut tx = pool.begin().await?;
    let now = Utc::now().to_rfc3339();
    let sent = sqlx::query(
        "UPDATE telegram_outbox SET state='sent', last_error=NULL, updated_at=?2, sent_at=?2 \
         WHERE id=?1 AND state IN ('uncertain','sending')",
    )
    .bind(id)
    .bind(&now)
    .execute(&mut *tx)
    .await?;
    if sent.rows_affected() > 0 {
        sqlx::query(
            "UPDATE telegram_group_bindings SET last_proactive_at=?2 \
             WHERE EXISTS (SELECT 1 FROM telegram_outbox outbox WHERE outbox.id=?1 \
               AND outbox.is_proactive=1 AND outbox.bot_id=telegram_group_bindings.bot_id \
               AND outbox.chat_id=telegram_group_bindings.chat_id \
               AND COALESCE(outbox.message_thread_id,0)=telegram_group_bindings.thread_id)",
        )
        .bind(id)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

pub(super) async fn retry_outbox(
    pool: &SqlitePool,
    id: &str,
    attempts: i64,
    reason: &str,
    retry_after_secs: Option<u64>,
) -> Result<()> {
    let exponential = 2_u64.saturating_pow(attempts.min(8) as u32).min(300);
    let delay = retry_after_secs
        .unwrap_or(exponential)
        .clamp(1, u32::MAX as u64);
    let now = Utc::now();
    let next_attempt = now + Duration::seconds(delay as i64);
    sqlx::query(
        "UPDATE telegram_outbox SET state='pending',attempts=?2, last_error=?3, next_attempt_at=?4, \
         updated_at=?5 WHERE id=?1 AND state IN ('uncertain','sending') AND attempts=?2",
    )
    .bind(id)
    .bind(attempts)
    .bind(reason)
    .bind(next_attempt.to_rfc3339())
    .bind(now.to_rfc3339())
    .execute(pool)
    .await?;
    Ok(())
}

pub(super) fn split_telegram_text(text: &str) -> Vec<String> {
    const LIMIT: usize = 4096;
    let text = if text.trim().is_empty() {
        "The agent returned no text."
    } else {
        text
    };
    let mut chunks = Vec::new();
    let mut current = String::new();
    let mut units = 0;
    for ch in text.chars() {
        let char_units = ch.len_utf16();
        if units + char_units > LIMIT && !current.is_empty() {
            chunks.push(std::mem::take(&mut current));
            units = 0;
        }
        current.push(ch);
        units += char_units;
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    if chunks.is_empty() {
        chunks.push("The agent returned no text.".to_owned());
    }
    chunks
}

#[cfg(test)]
#[path = "storage_tests.rs"]
mod tests;
