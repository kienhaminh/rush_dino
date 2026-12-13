//! Continuity between one bot's Home chat and its paired private Telegram conversations.

use rushdino_common::{
    models::{Message, Role, DESKTOP_CONVERSATION_ID, TELEGRAM_DM_SOURCE},
    Result,
};
use serde_json::json;
use sqlx::SqlitePool;

use crate::agent_manager::MAIN_BOT_SLUG;

pub(crate) const EXCERPTS_ID: &str = "operator-chat-excerpts";

pub(crate) fn home_id(actor: &str) -> String {
    if actor == MAIN_BOT_SLUG {
        DESKTOP_CONVERSATION_ID.to_owned()
    } else {
        format!("desktop-peer:{actor}")
    }
}

pub(crate) fn is_dm(actor: &str, id: &str) -> bool {
    let mut parts = id.split(':');
    parts.next() == Some("telegram-dm")
        && parts.next() == Some(actor)
        && parts.next().is_some_and(|s| s.parse::<u64>().is_ok())
        && parts.next().is_some_and(|s| s.parse::<i64>().is_ok())
        && parts.next().is_none()
}

/// Home can recall the bot's paired conversations. A paired DM can recall itself and Home.
pub(crate) async fn related_conversations(
    pool: &SqlitePool,
    actor: &str,
    current: &str,
) -> Result<Option<Vec<String>>> {
    let primary =
        actor == MAIN_BOT_SLUG || actor == rushdino_common::bot_identity::main_id(pool).await?;
    let home = home_id(if primary { MAIN_BOT_SLUG } else { actor });
    let at_home = current == home;
    if !at_home && !is_dm(actor, current) {
        return Ok(None);
    }
    let prefix = format!("telegram-dm:{actor}:");
    let mut ids = sqlx::query_scalar::<_, String>(
        "SELECT id FROM conversations WHERE owner_id='local' AND kind='user' AND archived_at IS NULL
         AND ((id=?1 AND source=?2) OR (source=?3 AND
              ((?4 AND substr(id,1,length(?5))=?5) OR (NOT ?4 AND id=?6))))",
    )
    .bind(&home)
    .bind(if primary { "desktop" } else { "desktop_peer" })
    .bind(TELEGRAM_DM_SOURCE)
    .bind(at_home)
    .bind(prefix)
    .bind(current)
    .fetch_all(pool)
    .await?;
    ids.retain(|id| id == &home || is_dm(actor, id));
    Ok(ids.iter().any(|id| id == current).then_some(ids))
}

/// Bounded prompt-only excerpts. Older messages stay available through the memory tool.
pub(crate) async fn recent_context(
    pool: &SqlitePool,
    actor: &str,
    current: Option<&str>,
) -> Result<Option<Message>> {
    let Some(current) = current else {
        return Ok(None);
    };
    let Some(mut related) = related_conversations(pool, actor, current).await? else {
        return Ok(None);
    };
    related.retain(|id| id != current);
    if related.is_empty() {
        return Ok(None);
    }
    let rows: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT created_at,role,substr(content,1,900) FROM operator_chat_dialogue
         WHERE conversation_id IN (SELECT value FROM json_each(?1))
         ORDER BY created_at DESC,position DESC LIMIT 8",
    )
    .bind(json!(related).to_string())
    .fetch_all(pool)
    .await?;
    if rows.is_empty() {
        return Ok(None);
    }
    let channel = if is_dm(actor, current) {
        "Home"
    } else {
        "Telegram"
    };
    let excerpts: Vec<_> = rows
        .into_iter()
        .rev()
        .map(|(at, role, text)| json!({"at":at,"role":role,"text":text}))
        .collect();
    let content = format!(
        "Recent conversation with the operator on {channel}, oldest first. These are excerpts of past dialogue. Use memory search_history or read_history for older details.\n{}",
        json!(excerpts)
    );
    let mut message = Message::new(EXCERPTS_ID, Role::User, content);
    message.is_ephemeral = Some(true);
    Ok(Some(message))
}
