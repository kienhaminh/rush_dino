//! User-visible delivery intents, committed with their authoritative source.
use chrono::Utc;
use sqlx::SqliteConnection;

use crate::{models::Message, AppError, Result, RichContent};

pub async fn publish_progress(
    connection: &mut SqliteConnection,
    conversation_id: &str,
    run_id: &str,
    text: &str,
) -> Result<String> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > 2000 {
        return Err(AppError::Validation(
            "Updates must contain 1 to 2000 characters.".into(),
        ));
    }
    let id = format!("progress:{run_id}:{}", crate::digest::sha256_hex(text));
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM user_notifications WHERE id=?)")
            .bind(&id)
            .fetch_one(&mut *connection)
            .await?;
    if exists {
        return Ok(id);
    }
    let (count, recent): (i64, bool) = sqlx::query_as("SELECT count(*),COALESCE(MAX(unixepoch(created_at,'subsec'))>unixepoch('now','-15 seconds','subsec'),0) FROM user_notifications WHERE run_id=? AND kind='progress'")
        .bind(run_id).fetch_one(&mut *connection).await?;
    if count >= 3 || recent {
        return Err(AppError::Conflict("Keep updates for meaningful milestones: at most 3 per run and 15 seconds apart. Continue working instead of retrying this update.".into()));
    }
    sqlx::query("INSERT INTO user_notifications(id,conversation_id,run_id,kind,text,created_at) VALUES(?,?,?,'progress',?,?)")
        .bind(&id).bind(conversation_id).bind(run_id).bind(text).bind(Utc::now().to_rfc3339())
        .execute(connection).await?;
    Ok(id)
}

/// Inserts an idempotent runtime notice keyed by `user_message_id` when a detected follow-up
/// pinned instruction exceeds or crowds out the active pin budget.
pub async fn publish_pin_budget_notice(
    pool: &sqlx::SqlitePool,
    conversation_id: &str,
    run_id: &str,
    user_message_id: &str,
    text: &str,
) -> Result<bool> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(false);
    }
    let id = format!("pin_budget:{user_message_id}");
    let inserted = sqlx::query(
        "INSERT OR IGNORE INTO user_notifications(id,conversation_id,run_id,kind,text,created_at) VALUES(?1,?2,?3,'progress',?4,?5)",
    )
    .bind(id)
    .bind(conversation_id)
    .bind(run_id)
    .bind(text)
    .bind(Utc::now().to_rfc3339())
    .execute(pool)
    .await?;
    Ok(inserted.rows_affected() > 0)
}

pub async fn record_outcome(connection: &mut SqliteConnection, message_id: &str) -> Result<()> {
    sqlx::query("INSERT OR IGNORE INTO user_notifications(id,conversation_id,message_id,kind,text,created_at) SELECT 'outcome:'||id,conversation_id,id,'outcome',content,created_at FROM messages WHERE id=? AND role='assistant' AND trim(content)<>''")
        .bind(message_id).execute(connection).await?;
    Ok(())
}

pub async fn link_progress_final(
    connection: &mut SqliteConnection,
    conversation_id: &str,
    run_id: &str,
    message: &Message,
) -> Result<()> {
    let latest: Option<(String, String)> = sqlx::query_as("SELECT id,text FROM user_notifications WHERE conversation_id=? AND run_id=? AND kind='progress' ORDER BY created_at DESC,rowid DESC LIMIT 1")
        .bind(conversation_id).bind(run_id).fetch_optional(&mut *connection).await?;
    if let Some((id, text)) = latest {
        let matches = match &message.rich_content {
            Some(content) => *content == RichContent::from_markdown(text),
            None => text == message.content.trim(),
        };
        if matches {
            sqlx::query("UPDATE user_notifications SET final_message_id=? WHERE id=?")
                .bind(&message.id)
                .bind(id)
                .execute(connection)
                .await?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "user_notifications_tests.rs"]
mod tests;
