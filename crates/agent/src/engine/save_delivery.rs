//! Publish confirmed Desktop receipts without waking a model. Both completion
//! orders use the same durable query and the same transaction on restart.
use super::{delivery_message, task_result_text, AgentEngine};
use crate::{
    conversation::ConversationManager,
    safety::link_check::{
        links_personal_file, space_file_link, space_relative_path, PERSONAL_SPACE_ID,
    },
};
use rushdino_common::{rich_content::source_link, Result};

impl AgentEngine {
    pub async fn deliver_saved_files(&self) -> Result<()> {
        publish_ready(&self.conversation).await
    }
}

async fn publish_ready(chat: &ConversationManager) -> Result<()> {
    let pool = chat.pool();
    let jobs: Vec<String> = sqlx::query_scalar("SELECT id FROM ready_save_links")
        .fetch_all(pool.as_ref())
        .await?;
    for id in jobs {
        if let Err(error) = publish_one(chat, &id).await {
            tracing::warn!(job_id=%id, %error, "Desktop save link remains pending");
        }
    }
    Ok(())
}

async fn publish_one(chat: &ConversationManager, id: &str) -> Result<()> {
    let pool = chat.pool();
    // Recheck the source, audience, device grant and revision under the
    // same writer lock as the reply and its acknowledgement.
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let receipt: Option<(String, String, String, i64)> = sqlx::query_as(
            "SELECT path, conversation, origin_run_id, source_position FROM ready_save_links WHERE id=?",
        ).bind(id).fetch_optional(&mut *tx).await?;
    let Some((path, conversation, run, position)) = receipt else {
        return Ok(());
    };
    sqlx::query("UPDATE space_local_jobs SET link_handled=1 WHERE id=?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    let url = space_file_link(PERSONAL_SPACE_ID, &path);
    if !space_relative_path(&path) || linked(&mut tx, &conversation, position, &path).await? {
        tx.commit().await?;
        return Ok(());
    }
    let msg = delivery_message(&format!("space-save:{id}"), &source_link(&path, &url));
    if chat
        .insert_message(&mut tx, &conversation, &msg, true)
        .await?
    {
        crate::conversation_completion::mirror_peer_reply(&mut tx, &conversation, &run, &msg)
            .await?;
        sqlx::query("UPDATE conversations SET updated_at=? WHERE id=?")
            .bind(msg.created_at.to_rfc3339())
            .bind(&conversation)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    chat.notify_commit(&conversation);
    Ok(())
}

async fn linked(
    db: &mut sqlx::SqliteConnection,
    conversation: &str,
    position: i64,
    path: &str,
) -> Result<bool> {
    // Markdown destinations may only survive in rich_content. Tool calls,
    // operator input and an older answer to a different request do not count.
    let rows: Vec<(String, Option<String>, String)> = sqlx::query_as(
        "SELECT content,rich_content,rich_content_encoding FROM messages
         WHERE conversation_id=?1 AND rowid>?2 AND role='assistant'
           AND (tool_calls IS NULL OR tool_calls IN ('','[]','null'))
           AND (instr(content,?3)>0 OR instr(rich_content,?3)>0)",
    )
    .bind(conversation)
    .bind(position)
    .bind("rushdino://space/")
    .fetch_all(db)
    .await?;
    for (content, raw, encoding) in rows {
        let rich =
            crate::conversation_storage::decode_rich_content(&content, raw.as_deref(), &encoding)
                .unwrap_or_else(|error| {
                    tracing::warn!(%error, "Checking plain text of unreadable Desktop message");
                    None
                });
        if links_personal_file(&task_result_text(&content, rich.as_ref()), path) {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
#[path = "save_delivery_tests.rs"]
mod tests;
