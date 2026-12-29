//! The chat's shared memory in every turn from that chat (docs/features/channels.md#chat-memory):
//! its headline and items, as the chat's speaking bots keep them with `memory`.

use crate::jev::JevClient;
use rushdino_common::{
    models::{Message, Role},
    prompt, Result,
};
use serde::Serialize;
use sqlx::SqlitePool;

pub(crate) const MEMORY_ID: &str = "channel-memory";

#[derive(sqlx::FromRow, Serialize, PartialEq)]
pub struct Item {
    id: String,
    pub kind: String,
    pub text: String,
    written_by: Option<String>,
    updated_at: String,
}

/// Shared by the ambient gate and chat. Only chat ranks lessons against
/// the request. Instructions cannot be evicted by recent notes.
pub async fn selected_items(pool: &SqlitePool, channel_id: &str) -> Result<Vec<Item>> {
    let items: Vec<Item> = sqlx::query_as(
        "SELECT i.id, i.kind, substr(i.text,1,600) AS text,
                COALESCE(NULLIF(trim(b.display_name),''), i.written_by) AS written_by, i.updated_at
         FROM channel_memory_items i LEFT JOIN bots b ON b.id=i.written_by
         WHERE i.channel_id=?1 AND (i.kind='instruction' OR i.id IN (
             SELECT id FROM channel_memory_items WHERE channel_id=?1 AND kind NOT IN ('instruction','lesson')
             ORDER BY updated_at DESC, id DESC LIMIT 8))
         ORDER BY CASE i.kind WHEN 'about' THEN 0 WHEN 'decided' THEN 1 WHEN 'instruction' THEN 2
                  WHEN 'open' THEN 3 ELSE 4 END, i.created_at, i.id",
    )
    .bind(channel_id)
    .fetch_all(pool)
    .await?;
    Ok(items)
}

async fn recent_lessons(pool: &SqlitePool, channel_id: &str) -> Result<Vec<Item>> {
    Ok(sqlx::query_as(
        "SELECT i.id, i.kind, substr(i.text,1,600) AS text,
                COALESCE(NULLIF(trim(b.display_name),''), i.written_by) AS written_by, i.updated_at
         FROM channel_memory_items i LEFT JOIN bots b ON b.id=i.written_by
         WHERE i.channel_id=? AND i.kind='lesson'
         ORDER BY i.updated_at DESC, i.id DESC LIMIT ?",
    )
    .bind(channel_id)
    .bind(crate::jev::MEMORY_BATCH as i64)
    .fetch_all(pool)
    .await?)
}

async fn ranked_lessons(
    pool: &SqlitePool,
    channel_id: &str,
    query: &str,
    client: &JevClient,
) -> Result<Option<Vec<Item>>> {
    let lessons = recent_lessons(pool, channel_id).await?;
    if lessons.is_empty() {
        return Ok(None);
    }
    let texts: Vec<_> = lessons.iter().map(|item| item.text.clone()).collect();
    let Ok(scores) = client.rank_memory(query, &texts).await else {
        return Ok(None);
    };
    // Fall back to fresh recent notes if the channel changed during ranking.
    if scores.len() != lessons.len() || recent_lessons(pool, channel_id).await? != lessons {
        return Ok(None);
    }
    let mut ranked: Vec<_> = scores
        .into_iter()
        .zip(lessons)
        .filter(|(score, _)| *score >= crate::jev::MEMORY_THRESHOLD)
        .collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
    Ok(Some(
        ranked.into_iter().take(3).map(|(_, item)| item).collect(),
    ))
}

/// The memory of `channel_id` as one ephemeral message, or `None` when the channel is gone.
pub(crate) async fn chat_memory(
    pool: &SqlitePool,
    channel_id: &str,
    query: &str,
    jev: Option<&JevClient>,
) -> Result<Option<Message>> {
    let ranked = match jev {
        Some(client) if !query.trim().is_empty() => {
            ranked_lessons(pool, channel_id, query, client).await?
        }
        _ => None,
    };
    let headline: Option<String> =
        sqlx::query_scalar("SELECT substr(headline,1,100) FROM channels WHERE id=?1")
            .bind(channel_id)
            .fetch_optional(pool)
            .await?;
    let Some(headline) = headline else {
        return Ok(None);
    };
    let mut items = selected_items(pool, channel_id).await?;
    if let Some(lessons) = ranked {
        items.extend(lessons);
    } else if !query.trim().is_empty() {
        let request = super::unified::words(query);
        let mut local: Vec<_> = recent_lessons(pool, channel_id)
            .await?
            .into_iter()
            .filter_map(|item| {
                let score = super::unified::topical_score(&request, "", &item.text);
                (score > 0).then_some((score, item))
            })
            .collect();
        local.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
        items.extend(local.into_iter().take(3).map(|(_, item)| item));
    }
    let header = prompt!(channel.memory);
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
