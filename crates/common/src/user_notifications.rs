//! User-visible delivery intents, committed with their authoritative source.
use chrono::Utc;
use sqlx::SqliteConnection;

use crate::{models::Message, rich_content::RichContentBlock, AppError, Result, RichContent};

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
        let has_ui_widget = message.rich_content.as_ref().is_some_and(|content| {
            content
                .blocks
                .iter()
                .any(|block| matches!(block, RichContentBlock::UiWidget { .. }))
        });
        if has_ui_widget {
            if let Some(content) = &message.rich_content {
                let non_widget_blocks: Vec<&RichContentBlock> = content
                    .blocks
                    .iter()
                    .filter(|block| !matches!(block, RichContentBlock::UiWidget { .. }))
                    .collect();
                let parsed_text = RichContent::from_markdown(&text);
                let parsed_refs: Vec<&RichContentBlock> = parsed_text.blocks.iter().collect();
                if parsed_refs == non_widget_blocks || text.trim() == message.content.trim() {
                    let is_channel: bool = sqlx::query_scalar(
                        "SELECT EXISTS(SELECT 1 FROM channels WHERE conversation_id=?)",
                    )
                    .bind(conversation_id)
                    .fetch_one(&mut *connection)
                    .await?;
                    if is_channel {
                        sqlx::query("UPDATE user_notifications SET final_message_id=? WHERE id=?")
                            .bind(&message.id)
                            .bind(&id)
                            .execute(&mut *connection)
                            .await?;
                    } else {
                        sqlx::query("DELETE FROM user_notifications WHERE id=?")
                            .bind(&id)
                            .execute(&mut *connection)
                            .await?;
                    }
                }
            }
        } else {
            let matches = match &message.rich_content {
                Some(content) => {
                    let parsed = RichContent::from_markdown(&text);
                    // Attachment mirrors retain the original Markdown link as fallback.
                    content.blocks == parsed.blocks
                        && (content.fallback_text == parsed.fallback_text
                            || (content.fallback_text == text && message.content.trim() == text))
                }
                None => text == message.content.trim(),
            };
            if matches {
                sqlx::query("UPDATE user_notifications SET final_message_id=? WHERE id=?")
                    .bind(&message.id)
                    .bind(&id)
                    .execute(&mut *connection)
                    .await?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "user_notifications_tests.rs"]
mod tests;
