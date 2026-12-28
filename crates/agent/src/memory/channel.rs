//! The chat's shared memory in every turn from that chat (docs/features/channels.md#chat-memory):
//! its headline and items, as the chat's speaking bots keep them with `memory`.

use rushdino_common::{
    chat_prompt,
    models::{Message, Role},
    Result,
};
use serde::Serialize;
use sqlx::SqlitePool;

pub(crate) const MEMORY_ID: &str = "channel-memory";

#[derive(sqlx::FromRow, Serialize)]
pub struct Item {
    id: String,
    pub kind: String,
    pub text: String,
    written_by: Option<String>,
    updated_at: String,
}

/// Shared by the ambient gate and chat. Instructions cannot be evicted by recent notes.
pub async fn selected_items(pool: &SqlitePool, channel_id: &str) -> Result<Vec<Item>> {
    let items: Vec<Item> = sqlx::query_as(
        "SELECT i.id, i.kind, substr(i.text,1,600) AS text,
                COALESCE(NULLIF(trim(b.display_name),''), i.written_by) AS written_by, i.updated_at
         FROM channel_memory_items i LEFT JOIN bots b ON b.id=i.written_by
         WHERE i.channel_id=?1 AND (i.kind='instruction' OR i.id IN (
             SELECT id FROM channel_memory_items WHERE channel_id=?1 AND kind<>'instruction'
             ORDER BY updated_at DESC, id DESC LIMIT 8))
         ORDER BY CASE i.kind WHEN 'about' THEN 0 WHEN 'decided' THEN 1 WHEN 'instruction' THEN 2
                  WHEN 'open' THEN 3 ELSE 4 END, i.created_at, i.id",
    )
    .bind(channel_id)
    .fetch_all(pool)
    .await?;
    Ok(items)
}

/// The memory of `channel_id` as one ephemeral message, or `None` when the channel is gone.
pub(crate) async fn chat_memory(pool: &SqlitePool, channel_id: &str) -> Result<Option<Message>> {
    let headline: Option<String> =
        sqlx::query_scalar("SELECT substr(headline,1,100) FROM channels WHERE id=?1")
            .bind(channel_id)
            .fetch_optional(pool)
            .await?;
    let Some(headline) = headline else {
        return Ok(None);
    };
    let items = selected_items(pool, channel_id).await?;
    let header = chat_prompt!(channel.memory);
    let mut message = Message::new(
        MEMORY_ID,
        Role::User,
        format!(
            "{header}\n{}",
            serde_json::json!({ "headline": headline, "items": items })
        ),
    );
    message.is_ephemeral = Some(true);
    Ok(Some(message))
}

#[cfg(test)]
#[path = "channel_tests.rs"]
mod tests;
