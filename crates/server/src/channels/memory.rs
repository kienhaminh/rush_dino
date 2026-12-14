//! A chat's shared memory (docs/features/channels.md#chat-memory): short items the chat's
//! speaking bots keep during the conversation, and its one-line headline. It is untrusted text
//! from the chat: it reaches only that chat's own turns and the operator's review page.

use std::collections::HashSet;

use chrono::Utc;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

use rushdino_agent::runtime_context::ToolExecutionContext;
use rushdino_common::{AppError, Result};

use super::managed::{own_channel, plain_text, refused, seat_of, HEADLINE_MAX_CHARS};
use super::review::{bot_names, channel_operator_ids, name_of, require_channel};
use super::ChannelPlatformRegistry;

/// One item stays short, so the whole memory fits in every turn.
pub const ITEM_MAX_CHARS: usize = 300;
/// Items one chat holds; past it the bots merge or remove before adding.
pub const MAX_ITEMS: usize = 30;

/// What an item records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemoryKind {
    /// What the chat is about: who is here, what they want, where things stand.
    About,
    /// Something agreed or settled.
    Decided,
    /// A standing instruction the operator or staff gave in the chat.
    Instruction,
    /// A question or task still open.
    Open,
    /// Something the bots learned about working in this chat.
    Lesson,
}

impl MemoryKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::About => "about",
            Self::Decided => "decided",
            Self::Instruction => "instruction",
            Self::Open => "open",
            Self::Lesson => "lesson",
        }
    }

    fn parse(raw: &str) -> Self {
        match raw {
            "decided" => Self::Decided,
            "instruction" => Self::Instruction,
            "open" => Self::Open,
            "lesson" => Self::Lesson,
            _ => Self::About,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelMemoryItem {
    pub id: String,
    pub kind: MemoryKind,
    pub text: String,
    /// The platform's id for the message the item came from.
    pub source_message_id: Option<String>,
    pub written_by: Option<String>,
    pub written_by_name: Option<String>,
    pub updated_at: String,
}

/// A chat's memory: its headline and items, grouped by kind in the order above, oldest first.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelMemoryView {
    pub channel_id: String,
    pub headline: String,
    pub items: Vec<ChannelMemoryItem>,
    /// Items that still fit before the bots must merge or remove some.
    pub items_left: usize,
}

/// One change a speaking bot makes to its chat's memory.
pub(crate) enum MemoryChange {
    Add {
        kind: MemoryKind,
        text: String,
        source_message_id: Option<String>,
    },
    Update {
        item_id: String,
        text: String,
        source_message_id: Option<String>,
    },
    Remove {
        item_id: String,
        source_message_id: Option<String>,
    },
    Headline {
        text: String,
    },
}

/// The memory of a channel, for the operator's review page.
pub(crate) async fn channel_memory(
    pool: &SqlitePool,
    channel_id: &str,
) -> Result<ChannelMemoryView> {
    require_channel(pool, channel_id).await?;
    memory_of(pool, channel_id).await
}

/// The memory of the chat a turn came from, for any bot seated there.
pub(crate) async fn read_memory(
    pool: &SqlitePool,
    ctx: &ToolExecutionContext,
) -> Result<ChannelMemoryView> {
    let channel_id = own_channel(ctx)?;
    if seat_of(pool, &channel_id, ctx.actor_id.trim())
        .await?
        .is_none()
    {
        return Err(refused(
            "channel_seat_required",
            "you hold no seat in this channel",
        ));
    }
    memory_of(pool, &channel_id).await
}

/// Changes the memory of the chat a turn came from; its lead and members may, observers only
/// read. An instruction is added, changed or removed only on a message from the operator or
/// staff, so nobody else in the chat can make or unmake one.
pub(crate) async fn change_memory(
    pool: &SqlitePool,
    platforms: Option<&ChannelPlatformRegistry>,
    ctx: &ToolExecutionContext,
    change: MemoryChange,
) -> Result<ChannelMemoryView> {
    let channel_id = own_channel(ctx)?;
    if !matches!(
        seat_of(pool, &channel_id, ctx.actor_id.trim())
            .await?
            .as_deref(),
        Some("lead" | "member")
    ) {
        return Err(refused(
            "channel_speaking_seat_required",
            "only a lead or member seat changes this chat's memory",
        ));
    }
    let operator_ids = channel_operator_ids(pool, platforms, &channel_id).await?;
    apply_change(pool, ctx, &channel_id, &operator_ids, change).await
}

/// `change` made by a speaking bot in `channel_id`; `operator_ids` are the operator's user ids
/// on the chat's platform.
async fn apply_change(
    pool: &SqlitePool,
    ctx: &ToolExecutionContext,
    channel_id: &str,
    operator_ids: &HashSet<String>,
    change: MemoryChange,
) -> Result<ChannelMemoryView> {
    let channel_id = channel_id.to_owned();
    let bot_id = ctx.actor_id.trim();
    let now = Utc::now().to_rfc3339();
    match change {
        MemoryChange::Add {
            kind,
            text,
            source_message_id,
        } => {
            let text = item_text(&text)?;
            let count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM channel_memory_items WHERE channel_id = ?1",
            )
            .bind(&channel_id)
            .fetch_one(pool)
            .await?;
            if usize::try_from(count).unwrap_or(usize::MAX) >= MAX_ITEMS {
                return Err(AppError::Validation(format!(
                    "this chat's memory is full ({MAX_ITEMS} items): merge or remove items first"
                )));
            }
            let source = source_for(
                pool,
                ctx,
                &channel_id,
                source_message_id.as_deref(),
                kind,
                operator_ids,
            )
            .await?;
            sqlx::query(
                "INSERT INTO channel_memory_items \
                 (id, channel_id, kind, text, source_message_id, written_by, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
            )
            .bind(uuid::Uuid::new_v4().to_string())
            .bind(&channel_id)
            .bind(kind.as_str())
            .bind(&text)
            .bind(source)
            .bind(bot_id)
            .bind(&now)
            .execute(pool)
            .await?;
        }
        MemoryChange::Update {
            item_id,
            text,
            source_message_id,
        } => {
            let text = item_text(&text)?;
            let kind = kind_of(pool, &channel_id, &item_id).await?;
            let source = source_for(
                pool,
                ctx,
                &channel_id,
                source_message_id.as_deref(),
                kind,
                operator_ids,
            )
            .await?;
            sqlx::query(
                "UPDATE channel_memory_items SET text = ?3, written_by = ?4, updated_at = ?5, \
                 source_message_id = COALESCE(?6, source_message_id) \
                 WHERE id = ?1 AND channel_id = ?2",
            )
            .bind(&item_id)
            .bind(&channel_id)
            .bind(&text)
            .bind(bot_id)
            .bind(&now)
            .bind(source)
            .execute(pool)
            .await?;
        }
        MemoryChange::Remove {
            item_id,
            source_message_id,
        } => {
            let kind = kind_of(pool, &channel_id, &item_id).await?;
            source_for(
                pool,
                ctx,
                &channel_id,
                source_message_id.as_deref(),
                kind,
                operator_ids,
            )
            .await?;
            sqlx::query("DELETE FROM channel_memory_items WHERE id = ?1 AND channel_id = ?2")
                .bind(&item_id)
                .bind(&channel_id)
                .execute(pool)
                .await?;
        }
        MemoryChange::Headline { text } => {
            let headline = plain_text(&text);
            let count = headline.chars().count();
            if count == 0 || count > HEADLINE_MAX_CHARS {
                return Err(AppError::Validation(format!(
                    "headline must be 1 to {HEADLINE_MAX_CHARS} characters of plain text (got {count})"
                )));
            }
            sqlx::query("UPDATE channels SET headline = ?2 WHERE id = ?1")
                .bind(&channel_id)
                .bind(&headline)
                .execute(pool)
                .await?;
        }
    }
    memory_of(pool, &channel_id).await
}

fn item_text(raw: &str) -> Result<String> {
    let text = plain_text(raw);
    let count = text.chars().count();
    if count == 0 || count > ITEM_MAX_CHARS {
        return Err(AppError::Validation(format!(
            "an item must be 1 to {ITEM_MAX_CHARS} characters of plain text (got {count}); \
             split it or say it shorter"
        )));
    }
    Ok(text)
}

async fn kind_of(pool: &SqlitePool, channel_id: &str, item_id: &str) -> Result<MemoryKind> {
    let kind: Option<String> = sqlx::query_scalar(
        "SELECT kind FROM channel_memory_items WHERE id = ?1 AND channel_id = ?2",
    )
    .bind(item_id)
    .bind(channel_id)
    .fetch_optional(pool)
    .await?;
    kind.map(|kind| MemoryKind::parse(&kind))
        .ok_or_else(|| AppError::NotFound(format!("this chat's memory has no item '{item_id}'")))
}

/// The stored id of the message an item comes from: `platform_message_id` when the bot cites
/// one, else the message that started this turn. An instruction must come from an incoming
/// message by the operator or staff; other kinds may come from any message in the chat, or none.
async fn source_for(
    pool: &SqlitePool,
    ctx: &ToolExecutionContext,
    channel_id: &str,
    platform_message_id: Option<&str>,
    kind: MemoryKind,
    operator_ids: &HashSet<String>,
) -> Result<Option<String>> {
    const SOURCE: &str = "SELECT m.id, m.direction, m.sender_user_id, \
            EXISTS (SELECT 1 FROM channel_participants p JOIN channels c ON c.id = m.channel_id \
                    WHERE p.platform = c.platform AND p.platform_user_id = m.sender_user_id \
                      AND p.role = 'staff') AS staff \
         FROM channel_messages m WHERE m.channel_id = ?1";
    let platform_message_id = platform_message_id
        .map(str::trim)
        .filter(|id| !id.is_empty());
    let row = if let Some(platform_message_id) = platform_message_id {
        let row = sqlx::query(&format!(
            "{SOURCE} AND m.platform_message_id = ?2 \
             ORDER BY m.direction = 'in' DESC, m.created_at DESC LIMIT 1"
        ))
        .bind(channel_id)
        .bind(platform_message_id)
        .fetch_optional(pool)
        .await?;
        Some(row.ok_or_else(|| {
            AppError::NotFound(format!("this chat has no message '{platform_message_id}'"))
        })?)
    } else if let Some(receipt) = ctx.channel_receipt_id.as_deref() {
        sqlx::query(&format!(
            "{SOURCE} AND m.direction = 'in' AND m.id = COALESCE( \
               (SELECT id FROM channel_messages WHERE agent_message_id = ?2 AND channel_id = ?1 \
                  AND direction = 'in' LIMIT 1), \
               (SELECT t.inbound_id FROM channel_message_turns t \
                  JOIN channel_messages inbound ON inbound.id = t.inbound_id \
                  WHERE t.agent_message_id = ?2 AND inbound.channel_id = ?1 LIMIT 1))"
        ))
        .bind(channel_id)
        .bind(receipt)
        .fetch_optional(pool)
        .await?
    } else {
        None
    };
    if kind == MemoryKind::Instruction {
        let trusted = row.as_ref().is_some_and(|row| {
            let sender: Option<String> = row.get("sender_user_id");
            row.get::<String, _>("direction") == "in"
                && (row.get::<bool, _>("staff")
                    || sender.is_some_and(|sender| operator_ids.contains(&sender)))
        });
        if !trusted {
            return Err(refused(
                "instruction_source_not_trusted",
                "only the operator or staff make, change or remove this chat's instructions: do it \
                 in the turn their message started, or cite that message; note anyone else's wish \
                 as about or open instead",
            ));
        }
    }
    Ok(row.map(|row| row.get("id")))
}

async fn memory_of(pool: &SqlitePool, channel_id: &str) -> Result<ChannelMemoryView> {
    let names = bot_names(pool).await?;
    let headline: String = sqlx::query_scalar("SELECT headline FROM channels WHERE id = ?1")
        .bind(channel_id)
        .fetch_optional(pool)
        .await?
        .unwrap_or_default();
    let rows = sqlx::query(
        "SELECT i.id, i.kind, i.text, i.written_by, i.updated_at, m.platform_message_id \
         FROM channel_memory_items i \
         LEFT JOIN channel_messages m ON m.id = i.source_message_id \
         WHERE i.channel_id = ?1 \
         ORDER BY CASE i.kind WHEN 'about' THEN 0 WHEN 'decided' THEN 1 WHEN 'instruction' THEN 2 \
                  WHEN 'open' THEN 3 ELSE 4 END, i.created_at, i.id",
    )
    .bind(channel_id)
    .fetch_all(pool)
    .await?;
    let items: Vec<ChannelMemoryItem> = rows
        .into_iter()
        .map(|row| {
            let written_by: Option<String> = row.get("written_by");
            ChannelMemoryItem {
                id: row.get("id"),
                kind: MemoryKind::parse(&row.get::<String, _>("kind")),
                text: row.get("text"),
                source_message_id: row.get("platform_message_id"),
                written_by_name: written_by.as_deref().map(|id| name_of(&names, id)),
                written_by,
                updated_at: row.get("updated_at"),
            }
        })
        .collect();
    Ok(ChannelMemoryView {
        channel_id: channel_id.to_owned(),
        headline,
        items_left: MAX_ITEMS.saturating_sub(items.len()),
        items,
    })
}

#[cfg(test)]
#[path = "memory_tests.rs"]
mod tests;
