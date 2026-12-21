//! Dreaming keeps each active outside chat's shared memory current from new conversation text
//! and tidies existing items (docs/features/channels.md#chat-memory). It reads only text from
//! `channel_messages` (never tool outputs, images, or attachments) and never modifies `instruction`
//! items when reading untrusted chat messages.
use std::collections::{HashMap, HashSet};

use rushdino_common::{
    models::{Message, Role},
    AppError, Result,
};
use rushdino_providers::types::{ChatRequest, ThinkingLevel};
use serde::Deserialize;
use sqlx::SqlitePool;
use uuid::Uuid;

use super::{gather::tokens_of, runs};
use rushdino_agent::agent_manager::MAIN_BOT_SLUG;

/// Chats looked at per dream.
const PAGE: i64 = 20;
/// A memory this small is already easy to read when there are no new messages.
const MIN_ITEMS: i64 = 4;
/// Maximum memory items a chat holds.
const MAX_ITEMS: usize = 30;
/// Enough for the prompt, a memory snapshot, transcript excerpt, and reply.
pub(super) const RESERVE: u64 = 6000;
const ITEM_MAX_CHARS: usize = 300;
const HEADLINE_MAX_CHARS: usize = 80;
const MAX_MESSAGES_PER_PASS: i64 = 80;
const MESSAGE_MAX_CHARS: usize = 600;
const MAX_TRANSCRIPT_CHARS: usize = 16_000;
const REPLY_TOKENS: u32 = 1500;
const PROMPT: &str = include_str!("../../catalog/prompts/jobs/dreaming/chat-memory.md");

const NON_INSTRUCTION_KINDS: &[&str] = &["about", "decided", "open", "lesson"];

const ELIGIBLE_MESSAGE: &str = "m.channel_id = c.id AND m.rowid > c.memory_message_rowid \
    AND m.error IS NULL AND COALESCE(m.platform_message_id, '') NOT LIKE 'callback:%' \
    AND ((m.direction = 'out' AND m.state = 'sent') \
         OR (m.direction = 'in' AND m.state IN ('routed', 'skipped') \
             AND NOT EXISTS (SELECT 1 FROM channel_participants bp \
                             WHERE bp.platform = c.platform \
                               AND bp.platform_user_id = m.sender_user_id \
                               AND bp.role = 'blocked')))";

#[derive(sqlx::FromRow, Clone, Debug)]
pub(super) struct Item {
    pub id: String,
    pub kind: String,
    pub text: String,
    pub source_message_id: Option<String>,
    pub updated_at: String,
}

#[derive(sqlx::FromRow, Clone, Debug, PartialEq, Eq)]
pub(super) struct ChatMessage {
    pub rowid: i64,
    pub id: String,
    pub direction: String,
    pub at: String,
    pub speaker: String,
    pub text: String,
}

#[derive(Debug, Default)]
pub(super) struct FetchedMessages {
    pub messages: Vec<ChatMessage>,
    pub max_rowid: Option<i64>,
}

#[derive(sqlx::FromRow, Debug)]
pub(super) struct ChannelSnapshot {
    pub headline: String,
    pub memory_message_rowid: i64,
    pub has_untidied_items: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Reply {
    changes: Vec<Proposed>,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Proposed {
    Add {
        kind: String,
        text: String,
        #[serde(default)]
        message_id: Option<String>,
    },
    Merge {
        ids: Vec<String>,
        text: String,
    },
    Rewrite {
        id: String,
        text: String,
        #[serde(default)]
        message_id: Option<String>,
    },
    Retire {
        id: String,
    },
    Headline {
        text: String,
    },
}

/// A checked change, by stored item id.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Change {
    Add {
        kind: String,
        text: String,
        source_message_id: Option<String>,
    },
    /// Keep the first item with `text`, drop the others.
    Merge {
        keep: String,
        drop: Vec<String>,
        text: String,
        source_message_id: Option<String>,
    },
    Rewrite {
        id: String,
        text: String,
        source_message_id: Option<String>,
    },
    Retire {
        id: String,
    },
    Headline {
        text: String,
    },
}

fn is_invisible_format(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{061C}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{2069}'
            | '\u{FEFF}'
    )
}

/// Plain text on one line: control and invisible formatting characters (bidi overrides,
/// zero-width marks) and Markdown emphasis or code markers dropped, whitespace collapsed.
fn plain_text(raw: &str) -> String {
    let kept: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .filter(|c| !is_invisible_format(*c) && *c != '`')
        .collect();
    let kept = kept.replace("**", "").replace("__", "");
    let line = kept.split_whitespace().collect::<Vec<_>>().join(" ");
    line.trim_start_matches(['#', '>', ' ']).to_owned()
}

/// One line of plain text for a memory item, or `None` when empty or too long.
fn item_text(raw: &str) -> Option<String> {
    let text = plain_text(raw);
    (1..=ITEM_MAX_CHARS)
        .contains(&text.chars().count())
        .then_some(text)
}

/// One line of plain text for a channel headline, or `None` when empty or too long.
fn headline_text(raw: &str) -> Option<String> {
    let text = plain_text(raw);
    (1..=HEADLINE_MAX_CHARS)
        .contains(&text.chars().count())
        .then_some(text)
}

/// Removes inbound Telegram attachment blocks (image/PDF/file/error notices) while keeping
/// surrounding captions and normal user `>` quotes.
pub(super) fn strip_attachments(raw: &str) -> String {
    let mut kept = Vec::new();
    let mut skipping = false;
    for line in raw.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("> Telegram attachment") {
            skipping = true;
            continue;
        }
        if skipping {
            if trimmed.starts_with('>') {
                continue;
            }
            skipping = false;
        }
        kept.push(line);
    }
    kept.join("\n")
}

/// Plain conversation text suitable for Dreaming, or `None` when empty/attachment-only/`[NO_REPLY]`.
pub(super) fn conversation_text(raw: &str) -> Option<String> {
    let stripped = strip_attachments(raw);
    let cleaned = stripped
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let trimmed = cleaned.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("[NO_REPLY]") {
        return None;
    }
    Some(trimmed.chars().take(MESSAGE_MAX_CHARS).collect())
}

/// What the model sees: headline, items in memory order (`i1`, `i2`, ...), and new conversation
/// messages in chronological order (`m1`, `m2`, ...). DB IDs and `source_message_id` stay hidden.
fn prompt_input(headline: &str, items: &[Item], messages: &[ChatMessage]) -> String {
    let items: Vec<_> = items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            serde_json::json!({
                "id": format!("i{}", index + 1),
                "kind": item.kind,
                "text": item.text.chars().take(600).collect::<String>(),
                "updated_at": item.updated_at,
            })
        })
        .collect();
    let messages: Vec<_> = messages
        .iter()
        .enumerate()
        .map(|(index, message)| {
            serde_json::json!({
                "id": format!("m{}", index + 1),
                "at": message.at,
                "role": if message.direction == "in" { "person" } else { "bot" },
                "speaker": message.speaker,
                "text": message.text,
            })
        })
        .collect();
    serde_json::json!({
        "headline": headline,
        "items": items,
        "messages": messages,
    })
    .to_string()
}

/// Validates the reply's changes against `items` and `messages`; if any change breaks a rule,
/// the whole reply is dropped.
pub(super) fn plan(items: &[Item], messages: &[ChatMessage], reply: Reply) -> Result<Vec<Change>> {
    let invalid = |why: &str| AppError::Agent(format!("chat memory update rejected: {why}"));
    let has_messages = !messages.is_empty();
    let by_short: HashMap<String, &Item> = items
        .iter()
        .enumerate()
        .map(|(index, item)| (format!("i{}", index + 1), item))
        .collect();
    let by_msg: HashMap<String, &ChatMessage> = messages
        .iter()
        .enumerate()
        .map(|(index, message)| (format!("m{}", index + 1), message))
        .collect();
    let mut used = HashSet::new();
    let mut take = |short: &str| -> Result<&Item> {
        let item = by_short
            .get(short)
            .copied()
            .ok_or_else(|| invalid("unknown item"))?;
        if !used.insert(short.to_owned()) {
            return Err(invalid("an item is used twice"));
        }
        Ok(item)
    };
    let resolve_message = |short: Option<String>| -> Result<Option<String>> {
        match short {
            Some(id) => {
                if !has_messages {
                    return Err(invalid("message_id is only allowed when messages exist"));
                }
                let msg = by_msg
                    .get(&id)
                    .copied()
                    .ok_or_else(|| invalid("unknown message_id"))?;
                Ok(Some(msg.id.clone()))
            }
            None => Ok(None),
        }
    };

    let mut delta: isize = 0;
    let mut saw_headline = false;
    let mut changes = Vec::new();
    for proposed in reply.changes {
        changes.push(match proposed {
            Proposed::Add {
                kind,
                text,
                message_id,
            } => {
                if !has_messages {
                    return Err(invalid("cannot add items without new messages"));
                }
                if !NON_INSTRUCTION_KINDS.contains(&kind.as_str()) {
                    return Err(invalid("invalid kind for add"));
                }
                let source_message_id = resolve_message(message_id)?;
                delta += 1;
                Change::Add {
                    kind,
                    text: item_text(&text).ok_or_else(|| invalid("bad added text"))?,
                    source_message_id,
                }
            }
            Proposed::Merge { ids, text } => {
                if ids.len() < 2 {
                    return Err(invalid("a merge needs two or more items"));
                }
                let mut merged = ids.iter().map(|id| take(id)).collect::<Result<Vec<_>>>()?;
                let kind = &merged[0].kind;
                if merged.iter().any(|item| &item.kind != kind) {
                    return Err(invalid("a merge mixes kinds"));
                }
                if has_messages && kind == "instruction" {
                    return Err(invalid(
                        "instructions cannot be changed when reading messages",
                    ));
                }
                // The kept item is the one listed first in memory, so the merge keeps its place.
                merged.sort_by_key(|item| items.iter().position(|i| i.id == item.id));
                // A merged instruction still names a message the operator or staff wrote.
                let source_message_id = merged
                    .iter()
                    .filter(|item| item.source_message_id.is_some())
                    .max_by(|a, b| a.updated_at.cmp(&b.updated_at))
                    .and_then(|item| item.source_message_id.clone());
                delta -= isize::try_from(ids.len() - 1).unwrap_or(0);
                Change::Merge {
                    keep: merged[0].id.clone(),
                    drop: merged[1..].iter().map(|item| item.id.clone()).collect(),
                    text: item_text(&text).ok_or_else(|| invalid("bad merged text"))?,
                    source_message_id,
                }
            }
            Proposed::Rewrite {
                id,
                text,
                message_id,
            } => {
                let item = take(&id)?;
                if has_messages && item.kind == "instruction" {
                    return Err(invalid(
                        "instructions cannot be changed when reading messages",
                    ));
                }
                let source_message_id = if message_id.is_some() && item.kind == "instruction" {
                    return Err(invalid("instruction source cannot be replaced"));
                } else {
                    resolve_message(message_id)?
                };
                Change::Rewrite {
                    id: item.id.clone(),
                    text: item_text(&text).ok_or_else(|| invalid("bad rewritten text"))?,
                    source_message_id,
                }
            }
            Proposed::Retire { id } => {
                let item = take(&id)?;
                if item.kind == "instruction" {
                    return Err(invalid("an instruction is never retired"));
                }
                delta -= 1;
                Change::Retire {
                    id: item.id.clone(),
                }
            }
            Proposed::Headline { text } => {
                if !has_messages {
                    return Err(invalid("cannot update headline without new messages"));
                }
                if saw_headline {
                    return Err(invalid("only one headline change is allowed"));
                }
                saw_headline = true;
                Change::Headline {
                    text: headline_text(&text).ok_or_else(|| invalid("bad headline text"))?,
                }
            }
        });
    }
    let final_len = isize::try_from(items.len()).unwrap_or(isize::MAX) + delta;
    if final_len > isize::try_from(MAX_ITEMS).unwrap_or(isize::MAX) {
        return Err(invalid("memory would exceed the 30 item limit"));
    }
    Ok(changes)
}

/// Applies `changes` to the memory of `channel_id` as `items`/`current_headline` showed it,
/// and records progress. Returns `false`, changing nothing, when a bot modified the memory or
/// headline meanwhile.
pub(super) async fn apply(
    pool: &SqlitePool,
    channel_id: &str,
    items: &[Item],
    current_headline: &str,
    changes: &[Change],
    advance_rowid: Option<i64>,
) -> Result<bool> {
    let now = chrono::Utc::now().to_rfc3339();
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let current: Vec<(String, String)> =
        sqlx::query_as("SELECT id, updated_at FROM channel_memory_items WHERE channel_id=?1")
            .bind(channel_id)
            .fetch_all(&mut *tx)
            .await?;
    let seen: HashSet<(&str, &str)> = items
        .iter()
        .map(|item| (item.id.as_str(), item.updated_at.as_str()))
        .collect();
    if current.len() != seen.len()
        || current
            .iter()
            .any(|(id, at)| !seen.contains(&(id.as_str(), at.as_str())))
    {
        return Ok(false);
    }
    let updates_headline = changes
        .iter()
        .any(|change| matches!(change, Change::Headline { .. }));
    if updates_headline {
        let live_headline: Option<String> =
            sqlx::query_scalar("SELECT headline FROM channels WHERE id=?1")
                .bind(channel_id)
                .fetch_optional(&mut *tx)
                .await?;
        if live_headline.as_deref() != Some(current_headline) {
            return Ok(false);
        }
    }
    for change in changes {
        match change {
            Change::Add {
                kind,
                text,
                source_message_id,
            } => {
                sqlx::query(
                    "INSERT INTO channel_memory_items \
                     (id, channel_id, kind, text, source_message_id, written_by, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6, ?6)",
                )
                .bind(Uuid::new_v4().to_string())
                .bind(channel_id)
                .bind(kind)
                .bind(text)
                .bind(source_message_id)
                .bind(&now)
                .execute(&mut *tx)
                .await?;
            }
            Change::Merge {
                keep,
                drop,
                text,
                source_message_id,
            } => {
                sqlx::query(
                    "UPDATE channel_memory_items SET text=?2, source_message_id=?3, updated_at=?4
                     WHERE id=?1",
                )
                .bind(keep)
                .bind(text)
                .bind(source_message_id)
                .bind(&now)
                .execute(&mut *tx)
                .await?;
                for id in drop {
                    sqlx::query("DELETE FROM channel_memory_items WHERE id=?1")
                        .bind(id)
                        .execute(&mut *tx)
                        .await?;
                }
            }
            Change::Rewrite {
                id,
                text,
                source_message_id,
            } => {
                sqlx::query(
                    "UPDATE channel_memory_items \
                     SET text=?2, source_message_id=COALESCE(?3, source_message_id), updated_at=?4 \
                     WHERE id=?1",
                )
                .bind(id)
                .bind(text)
                .bind(source_message_id)
                .bind(&now)
                .execute(&mut *tx)
                .await?;
            }
            Change::Retire { id } => {
                sqlx::query("DELETE FROM channel_memory_items WHERE id=?1")
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
            }
            Change::Headline { text } => {
                sqlx::query("UPDATE channels SET headline=?2 WHERE id=?1")
                    .bind(channel_id)
                    .bind(text)
                    .execute(&mut *tx)
                    .await?;
            }
        }
    }
    mark_progressed(&mut tx, channel_id, &now, advance_rowid).await?;
    tx.commit().await?;
    Ok(true)
}

async fn mark_progressed(
    conn: &mut sqlx::SqliteConnection,
    channel_id: &str,
    at: &str,
    advance_rowid: Option<i64>,
) -> Result<()> {
    sqlx::query(
        "UPDATE channels SET memory_tidied_at=?2, \
         memory_message_rowid=MAX(memory_message_rowid, COALESCE(?3, memory_message_rowid)) \
         WHERE id=?1",
    )
    .bind(channel_id)
    .bind(at)
    .bind(advance_rowid)
    .execute(conn)
    .await?;
    Ok(())
}

async fn advance_cursor_only(pool: &SqlitePool, channel_id: &str, rowid: i64) -> Result<()> {
    sqlx::query(
        "UPDATE channels SET memory_message_rowid=MAX(memory_message_rowid, ?2) WHERE id=?1",
    )
    .bind(channel_id)
    .bind(rowid)
    .execute(pool)
    .await?;
    Ok(())
}

fn pending_clause() -> String {
    format!(
        "FROM channels c \
         WHERE c.state = 'active' \
           AND (EXISTS (SELECT 1 FROM channel_messages m WHERE {ELIGIBLE_MESSAGE}) \
                OR ((SELECT COUNT(*) FROM channel_memory_items i WHERE i.channel_id=c.id) >= ?1 \
                    AND EXISTS (SELECT 1 FROM channel_memory_items i WHERE i.channel_id=c.id \
                          AND (c.memory_tidied_at IS NULL \
                               OR julianday(i.updated_at) > julianday(c.memory_tidied_at)))))"
    )
}

/// Whether some active chat has new conversation messages or untidied memory items.
pub(super) async fn has_pending(pool: &SqlitePool) -> Result<bool> {
    let sql = format!("SELECT EXISTS(SELECT 1 {})", pending_clause());
    Ok(sqlx::query_scalar(&sql)
        .bind(MIN_ITEMS)
        .fetch_one(pool)
        .await?)
}

/// Active chats to update or tidy, never-dreamed and oldest-dreamed first, each with its lead.
pub(super) async fn pending(
    pool: &SqlitePool,
    limit: i64,
) -> Result<Vec<(String, Option<String>)>> {
    let sql = format!(
        "SELECT c.id, (SELECT s.bot_id FROM channel_seats s WHERE s.channel_id=c.id AND s.role='lead') \
         {} ORDER BY COALESCE(c.memory_tidied_at, ''), c.id LIMIT ?2",
        pending_clause()
    );
    Ok(sqlx::query_as(&sql)
        .bind(MIN_ITEMS)
        .bind(limit)
        .fetch_all(pool)
        .await?)
}

pub(super) async fn channel_snapshot(
    pool: &SqlitePool,
    channel_id: &str,
) -> Result<ChannelSnapshot> {
    Ok(sqlx::query_as(
        "SELECT c.headline, c.memory_message_rowid, \
                EXISTS(SELECT 1 FROM channel_memory_items i WHERE i.channel_id=c.id \
                       AND (c.memory_tidied_at IS NULL \
                            OR julianday(i.updated_at) > julianday(c.memory_tidied_at))) \
                AS has_untidied_items \
         FROM channels c WHERE c.id=?1",
    )
    .bind(channel_id)
    .fetch_one(pool)
    .await?)
}

/// Fetches eligible conversation messages newer than `after_rowid` from `channel_messages` only.
pub(super) async fn fetch_messages(
    pool: &SqlitePool,
    channel_id: &str,
    after_rowid: i64,
) -> Result<FetchedMessages> {
    let rows: Vec<ChatMessage> = sqlx::query_as(
        "SELECT m.rowid AS rowid, m.id, m.direction, \
                CASE m.direction WHEN 'in' THEN m.created_at ELSE m.updated_at END AS at, \
                CASE m.direction \
                    WHEN 'in' THEN COALESCE(NULLIF(trim(p.display_name),''), NULLIF(trim(m.sender_name),''), m.sender_user_id, 'Someone') \
                    ELSE COALESCE(NULLIF(trim(b.display_name),''), m.bot_id, 'Bot') \
                END AS speaker, \
                m.text \
         FROM channel_messages m \
         JOIN channels c ON c.id = m.channel_id \
         LEFT JOIN channel_participants p ON p.platform = c.platform AND p.platform_user_id = m.sender_user_id \
         LEFT JOIN bots b ON b.id = m.bot_id \
         WHERE m.channel_id = ?1 AND m.rowid > ?2 \
           AND m.error IS NULL AND COALESCE(m.platform_message_id, '') NOT LIKE 'callback:%' \
           AND ((m.direction = 'out' AND m.state = 'sent') \
                OR (m.direction = 'in' AND m.state IN ('routed', 'skipped') \
                    AND NOT EXISTS (SELECT 1 FROM channel_participants bp \
                                    WHERE bp.platform = c.platform \
                                      AND bp.platform_user_id = m.sender_user_id \
                                      AND bp.role = 'blocked'))) \
         ORDER BY m.rowid DESC LIMIT ?3",
    )
    .bind(channel_id)
    .bind(after_rowid)
    .bind(MAX_MESSAGES_PER_PASS)
    .fetch_all(pool)
    .await?;

    let max_rowid = rows.first().map(|r| r.rowid);
    let mut kept = Vec::new();
    let mut used_chars = 0usize;
    for mut row in rows {
        let Some(text) = conversation_text(&row.text) else {
            continue;
        };
        let cost = row.speaker.chars().count() + text.chars().count();
        if !kept.is_empty() && used_chars + cost > MAX_TRANSCRIPT_CHARS {
            break;
        }
        used_chars += cost;
        row.text = text;
        kept.push(row);
    }
    kept.reverse();
    Ok(FetchedMessages {
        messages: kept,
        max_rowid,
    })
}

pub(super) async fn items_of(pool: &SqlitePool, channel_id: &str) -> Result<Vec<Item>> {
    Ok(sqlx::query_as(
        "SELECT id, kind, text, source_message_id, updated_at FROM channel_memory_items
         WHERE channel_id=?1
         ORDER BY CASE kind WHEN 'about' THEN 0 WHEN 'decided' THEN 1 WHEN 'instruction' THEN 2
                  WHEN 'open' THEN 3 ELSE 4 END, created_at, id",
    )
    .bind(channel_id)
    .fetch_all(pool)
    .await?)
}

pub(super) struct Tidier<'a> {
    pub pool: &'a SqlitePool,
    pub routes: &'a super::routing::DreamRoutes<'a>,
    pub dream_id: &'a str,
    pub budget: u64,
    pub max_operations: usize,
}

impl Tidier<'_> {
    async fn ask(&self, route: &super::routing::DreamRoute<'_>, input: &str) -> Result<String> {
        let request = ChatRequest {
            messages: vec![
                Message::new(Uuid::new_v4().to_string(), Role::System, PROMPT),
                Message::new(Uuid::new_v4().to_string(), Role::User, input),
            ],
            tools: None,
            temperature: Some(0.0),
            max_tokens: Some(REPLY_TOKENS),
            model: Some(route.choice.model.clone()),
            thinking_level: Some(ThinkingLevel::Off),
            prompt_cache_key: None,
            system_layers: None,
            mcp_bridge: None,
            cli_sandbox: Default::default(),
            tools_off: false,
        };
        let response =
            crate::telemetry::chat(&route.choice.provider, request, "chat_memory", None).await?;
        let tokens = tokens_of(&response, &[PROMPT.to_owned(), input.to_owned()]);
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        runs::count_operations(
            &mut tx,
            self.dream_id,
            0,
            i64::try_from(tokens).unwrap_or(i64::MAX),
        )
        .await?;
        tx.commit().await?;
        if !response.tool_calls.is_empty() {
            return Err(AppError::Agent(
                "chat memory model attempted tool calls".into(),
            ));
        }
        Ok(response.content)
    }

    async fn tidy(&self, channel_id: &str, route: &super::routing::DreamRoute<'_>) -> Result<bool> {
        let snapshot = channel_snapshot(self.pool, channel_id).await?;
        let items = items_of(self.pool, channel_id).await?;
        let fetched = fetch_messages(self.pool, channel_id, snapshot.memory_message_rowid).await?;
        let needs_item_tidy =
            items.len() >= usize::try_from(MIN_ITEMS).unwrap_or(4) && snapshot.has_untidied_items;
        if fetched.messages.is_empty() && !needs_item_tidy {
            if let Some(max_rowid) = fetched.max_rowid {
                advance_cursor_only(self.pool, channel_id, max_rowid).await?;
            }
            return Ok(false);
        }
        let input = prompt_input(&snapshot.headline, &items, &fetched.messages);
        let raw = self.ask(route, &input).await?;
        let planned = serde_json::from_str::<Reply>(super::embedded_json(&raw).unwrap_or(&raw))
            .map_err(|e| AppError::Agent(format!("invalid chat memory update: {e}")))
            .and_then(|reply| plan(&items, &fetched.messages, reply));
        match planned {
            Ok(changes) => {
                if !apply(
                    self.pool,
                    channel_id,
                    &items,
                    &snapshot.headline,
                    &changes,
                    fetched.max_rowid,
                )
                .await?
                {
                    tracing::debug!(channel_id, "chat memory changed while dreaming; next dream");
                }
            }
            // A reply that breaks the rules changes nothing; advance past seen messages so it
            // does not loop forever.
            Err(error) => {
                tracing::warn!(channel_id, %error, "chat memory update dropped");
                let mut conn = self.pool.acquire().await?;
                mark_progressed(
                    &mut conn,
                    channel_id,
                    &chrono::Utc::now().to_rfc3339(),
                    fetched.max_rowid,
                )
                .await?;
            }
        }
        Ok(true)
    }

    /// Updates chats with new conversation text or untidied memory items, within the budget;
    /// returns how many chats invoked the model.
    pub async fn run(&self) -> Result<usize> {
        if self.budget < RESERVE {
            return Ok(0);
        }
        let start = u64::try_from(runs::get(self.pool, self.dream_id).await?.tokens).unwrap_or(0);
        let mut tidied = 0;
        for (channel_id, lead) in pending(self.pool, PAGE).await? {
            if tidied >= self.max_operations {
                break;
            }
            let spent = u64::try_from(runs::get(self.pool, self.dream_id).await?.tokens)
                .unwrap_or(0)
                .saturating_sub(start);
            if self.budget.saturating_sub(spent) < RESERVE {
                break;
            }
            let route = lead
                .as_deref()
                .map(|lead| self.routes.get(lead))
                .filter(Result::is_ok)
                .unwrap_or_else(|| self.routes.get(MAIN_BOT_SLUG));
            let route = match route {
                Ok(route) => route,
                Err(error) => {
                    tracing::warn!(%channel_id, %error, "no model to update a chat's memory");
                    continue;
                }
            };
            // A provider failure leaves the chat pending and ends the stage for this dream.
            if self.tidy(&channel_id, route).await? {
                tidied += 1;
            }
        }
        Ok(tidied)
    }
}

#[cfg(test)]
#[path = "chat_memory_tests.rs"]
mod tests;
