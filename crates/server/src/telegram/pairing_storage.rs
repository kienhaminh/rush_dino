use chrono::Utc;
use serde::Serialize;
use sqlx::SqlitePool;
use uuid::Uuid;

use rushdino_common::Result;

use super::client::TelegramMessage;

#[derive(Debug, Serialize)]
pub(super) struct PairedUser {
    pub user_id: i64,
    pub display_name: String,
    pub username: Option<String>,
}

#[derive(Debug)]
pub(super) struct PairingSnapshot {
    pub state: String,
    pub expires_at: Option<String>,
    pub bot_username: Option<String>,
    pub paired_users: Vec<PairedUser>,
}

/// Whether `user_id` is an allowlisted or paired owner of this bot connection.
pub(super) async fn is_owner(
    pool: &SqlitePool,
    allowed_user_ids: &[i64],
    fingerprint: &str,
    bot_id: i64,
    user_id: i64,
) -> Result<bool> {
    if allowed_user_ids.contains(&user_id) {
        return Ok(true);
    }
    is_paired_user(pool, fingerprint, bot_id, user_id).await
}

pub(super) async fn is_paired_user(
    pool: &SqlitePool,
    fingerprint: &str,
    bot_id: i64,
    user_id: i64,
) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM telegram_paired_users \
         WHERE connection_fingerprint=?1 AND bot_id=?2 AND user_id=?3)",
    )
    .bind(fingerprint)
    .bind(bot_id)
    .bind(user_id)
    .fetch_one(pool)
    .await?)
}

pub(super) async fn start_pairing_session(
    pool: &SqlitePool,
    code_hash: &str,
    fingerprint: &str,
    bot_id: i64,
    bot_username: &str,
    expires_at: &str,
) -> Result<String> {
    let id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    let mut tx = pool.begin().await?;
    sqlx::query(
        "UPDATE telegram_pairing_sessions SET state='cancelled', updated_at=?1 \
         WHERE state='pending'",
    )
    .bind(&now)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO telegram_pairing_sessions \
         (id,code_hash,connection_fingerprint,bot_id,bot_username,expires_at,state,created_at,updated_at) \
         VALUES (?1,?2,?3,?4,?5,?6,'pending',?7,?7)",
    )
    .bind(&id)
    .bind(code_hash)
    .bind(fingerprint)
    .bind(bot_id)
    .bind(bot_username)
    .bind(expires_at)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(id)
}

pub(super) async fn cancel_pairing_session(pool: &SqlitePool, id: &str) -> Result<()> {
    sqlx::query(
        "UPDATE telegram_pairing_sessions SET state='cancelled', updated_at=?2 \
         WHERE id=?1 AND state='pending'",
    )
    .bind(id)
    .bind(Utc::now().to_rfc3339())
    .execute(pool)
    .await?;
    Ok(())
}

pub(super) async fn cancel_pending_pairings(pool: &SqlitePool, fingerprint: &str) -> Result<()> {
    sqlx::query(
        "UPDATE telegram_pairing_sessions SET state='cancelled', updated_at=?2 \
         WHERE connection_fingerprint=?1 AND state='pending'",
    )
    .bind(fingerprint)
    .bind(Utc::now().to_rfc3339())
    .execute(pool)
    .await?;
    Ok(())
}

pub(super) async fn pairing_snapshot(
    pool: &SqlitePool,
    fingerprint: Option<&str>,
) -> Result<PairingSnapshot> {
    let Some(fingerprint) = fingerprint else {
        return Ok(PairingSnapshot {
            state: "idle".to_owned(),
            expires_at: None,
            bot_username: None,
            paired_users: Vec::new(),
        });
    };
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "UPDATE telegram_pairing_sessions SET state='expired', updated_at=?2 \
         WHERE connection_fingerprint=?1 AND state='pending' AND expires_at<=?2",
    )
    .bind(fingerprint)
    .bind(&now)
    .execute(pool)
    .await?;
    let latest = sqlx::query_as::<_, (String, Option<String>, Option<String>, Option<i64>)>(
        "SELECT state,expires_at,bot_username,bot_id FROM telegram_pairing_sessions \
         WHERE connection_fingerprint=?1 ORDER BY created_at DESC LIMIT 1",
    )
    .bind(fingerprint)
    .fetch_optional(pool)
    .await?;
    let paired_users = sqlx::query_as::<_, (i64, String, Option<String>)>(
        "SELECT user_id,display_name,username FROM telegram_paired_users \
         WHERE connection_fingerprint=?1 ORDER BY paired_at,user_id",
    )
    .bind(fingerprint)
    .fetch_all(pool)
    .await?
    .into_iter()
    .map(|row| PairedUser {
        user_id: row.0,
        display_name: row.1,
        username: row.2,
    })
    .collect::<Vec<_>>();
    let bot_username = match latest.as_ref() {
        Some((_, _, Some(username), _)) => Some(username.clone()),
        Some((_, _, None, Some(bot_id))) => {
            sqlx::query_scalar("SELECT username FROM telegram_bot_state WHERE bot_id=?1")
                .bind(bot_id)
                .fetch_optional(pool)
                .await?
        }
        _ => None,
    };
    let state = match latest.as_ref().map(|row| row.0.as_str()) {
        Some("pending") => "pending",
        _ if !paired_users.is_empty() => "paired",
        Some("expired") => "expired",
        _ => "idle",
    };
    let expires_at = matches!(state, "pending" | "expired")
        .then(|| latest.as_ref().and_then(|row| row.1.clone()))
        .flatten();
    Ok(PairingSnapshot {
        state: state.to_owned(),
        expires_at,
        bot_username,
        paired_users,
    })
}

pub(super) async fn revoke_paired_user(
    pool: &SqlitePool,
    fingerprint: &str,
    user_id: i64,
) -> Result<()> {
    sqlx::query("DELETE FROM telegram_paired_users WHERE connection_fingerprint=?1 AND user_id=?2")
        .bind(fingerprint)
        .bind(user_id)
        .execute(pool)
        .await?;
    Ok(())
}

pub(super) async fn ingest_pairing_control(
    pool: &SqlitePool,
    bot_id: i64,
    update_id: i64,
    message: &TelegramMessage,
    fingerprint: &str,
    code_hash: Option<&str>,
    eligible: bool,
) -> Result<()> {
    const CONFIRMATION: &str = "Your Telegram account is connected to RushDino.";
    let now = Utc::now().to_rfc3339();
    let user = message.from.as_ref();
    let display_name = user
        .map(|author| {
            [author.first_name.as_deref(), author.last_name.as_deref()]
                .into_iter()
                .flatten()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default();
    let mut tx = pool.begin().await?;
    let inserted = sqlx::query(
        "INSERT OR IGNORE INTO telegram_updates \
         (bot_id,update_id,chat_id,user_id,message_id,text,state,created_at,updated_at, \
          chat_type,author_display_name,author_username,direct_addressed) \
         VALUES (?1,?2,?3,?4,?5,NULL,'ignored',?6,?6,?7,?8,?9,0)",
    )
    .bind(bot_id)
    .bind(update_id)
    .bind(message.chat.id)
    .bind(user.map(|author| author.id))
    .bind(message.message_id)
    .bind(&now)
    .bind(&message.chat.kind)
    .bind(&display_name)
    .bind(user.and_then(|author| author.username.as_deref()))
    .execute(&mut *tx)
    .await?;
    if inserted.rows_affected() > 0 {
        if eligible {
            if let (Some(code_hash), Some(user)) = (code_hash, user) {
                let claimed = sqlx::query(
                    "UPDATE telegram_pairing_sessions SET state='paired',paired_user_id=?4,updated_at=?5 \
                     WHERE code_hash=?1 AND connection_fingerprint=?2 AND bot_id=?3 \
                       AND state='pending' AND expires_at>?5",
                )
                .bind(code_hash)
                .bind(fingerprint)
                .bind(bot_id)
                .bind(user.id)
                .bind(&now)
                .execute(&mut *tx)
                .await?
                .rows_affected()
                    > 0;
                if claimed {
                    sqlx::query(
                        "INSERT INTO telegram_paired_users \
                         (connection_fingerprint,bot_id,user_id,display_name,username,paired_at) \
                         VALUES (?1,?2,?3,?4,?5,?6) \
                         ON CONFLICT(connection_fingerprint,bot_id,user_id) DO UPDATE SET \
                           display_name=excluded.display_name,username=excluded.username,paired_at=excluded.paired_at",
                    )
                    .bind(fingerprint)
                    .bind(bot_id)
                    .bind(user.id)
                    .bind(if display_name.is_empty() {
                        user.id.to_string()
                    } else {
                        display_name
                    })
                    .bind(user.username.as_deref())
                    .bind(&now)
                    .execute(&mut *tx)
                    .await?;
                    sqlx::query(
                        "INSERT OR IGNORE INTO telegram_outbox \
                         (id,bot_id,chat_id,user_id,update_id,kind,chunk_index,text,state,attempts, \
                          next_attempt_at,created_at,updated_at,is_proactive) \
                         VALUES (?1,?2,?3,?4,?5,'pairing_confirmation',0,?6,'pending',0,?7,?7,?7,0)",
                    )
                    .bind(Uuid::new_v4().to_string())
                    .bind(bot_id)
                    .bind(message.chat.id)
                    .bind(user.id)
                    .bind(update_id)
                    .bind(CONFIRMATION)
                    .bind(&now)
                    .execute(&mut *tx)
                    .await?;
                }
            }
        }
        sqlx::query(
            "UPDATE telegram_bot_state SET next_update_offset=MAX(next_update_offset,?2), \
             updated_at=?3 WHERE bot_id=?1",
        )
        .bind(bot_id)
        .bind(update_id.saturating_add(1))
        .bind(&now)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}
