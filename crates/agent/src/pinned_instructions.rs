//! Pinned instructions: the user's explicit instructions, in their own words, delivered to Main and
//! to briefs at once, without waiting for Dreaming (ADR 0035). Its claim key is (subject, attribute); the attribute
//! comes from the claim attribute registry, where aliases name the same attribute. A newer pin on
//! the same key supersedes the older: the one the user gave later, whichever was stored first.
//! The Dreamer maintains pins: it may rephrase, retire or delete one, keeping the user's
//! original words in `original_text` and every change in the dream changelog; it never creates
//! one, and the operator changes pins only by telling Main.

use std::{collections::HashSet, sync::Arc};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{sqlite::SqliteRow, Row, SqlitePool};
use uuid::Uuid;

use rushdino_common::{AppError, Result};

use crate::jev::JevClient;

/// Characters of pin text delivered to one context when the configuration names no budget.
pub const DEFAULT_BUDGET_CHARS: usize = 2000;
const SUBJECT: &str = "user";
const MAX_ATTRIBUTE_CHARS: usize = 80;
const FALLBACK_ATTRIBUTE_WORDS: usize = 6;
const FALLBACK_DIGEST_BYTES: usize = 4;
const MAX_ATTRIBUTE_OPTIONS: i64 = 48;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PinnedInstruction {
    pub id: String,
    pub text: String,
    pub subject: String,
    pub attribute: String,
    pub conversation_id: Option<String>,
    pub source_message_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    /// The pin that replaced it; `None` while it is active or once removed. A pin is created
    /// already superseded when one on its key was given later.
    pub superseded_by: Option<String>,
}

/// A pin to create. `attribute` is any registry name or alias; a new name is registered.
#[derive(Debug, Clone, Default)]
pub struct NewPin {
    pub text: String,
    pub attribute: String,
    /// The user message that carried the instruction; creating twice from it adds nothing.
    pub source_message_id: Option<String>,
    pub conversation_id: Option<String>,
    /// When the user gave the instruction; now when unset.
    pub instructed_at: Option<DateTime<Utc>>,
}

#[derive(Clone)]
pub struct PinnedInstructions {
    pool: Arc<SqlitePool>,
    budget_chars: usize,
}

const COLUMNS: &str = "id,text,subject,attribute,conversation_id,source_message_id,\
                       created_at,updated_at,superseded_by";
const ACTIVE: &str = "superseded_by IS NULL AND removed_at IS NULL";

impl PinnedInstructions {
    pub fn new(pool: Arc<SqlitePool>, budget_chars: usize) -> Self {
        Self { pool, budget_chars }
    }

    pub fn budget_chars(&self) -> usize {
        self.budget_chars
    }

    /// Creates `pin`, superseding the active pin on its claim key unless a pin on the key, even
    /// a removed or superseded one, was given later: then `pin` is stored already superseded by
    /// the newest such pin. A pin already created from the
    /// same source message is returned unchanged.
    pub async fn create(&self, pin: NewPin) -> Result<PinnedInstruction> {
        let text = self.checked_text(&pin.text)?;
        if let Some(source) = &pin.source_message_id {
            if let Some(existing) = self.by_source(source).await? {
                return Ok(existing);
            }
        }
        let instructed_at = pin.instructed_at.unwrap_or_else(Utc::now);
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let attribute = resolve_attribute(&mut tx, &pin.attribute, &text).await?;
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        let on_key: Vec<(String, String)> = sqlx::query_as(
            "SELECT id, COALESCE(instructed_at, created_at) FROM pinned_instructions \
             WHERE subject=?1 AND attribute=?2",
        )
        .bind(SUBJECT)
        .bind(&attribute)
        .fetch_all(&mut *tx)
        .await?;
        let newer = on_key
            .into_iter()
            .filter_map(|(id, given)| Some((DateTime::parse_from_rfc3339(&given).ok()?, id)))
            .filter(|(given, _)| *given > instructed_at)
            .max()
            .map(|(_, newer)| newer);
        if newer.is_none() {
            sqlx::query(&format!(
                "UPDATE pinned_instructions SET superseded_by=?1, updated_at=?2 \
                 WHERE subject=?3 AND attribute=?4 AND {ACTIVE}"
            ))
            .bind(&id)
            .bind(&now)
            .bind(SUBJECT)
            .bind(&attribute)
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query(
            "INSERT INTO pinned_instructions \
             (id,text,subject,attribute,source_message_id,conversation_id,created_at,\
              updated_at,instructed_at,superseded_by,original_text) \
             VALUES (?1,?2,?3,?4,?5,?6,?7,?7,?8,?9,?2)",
        )
        .bind(&id)
        .bind(&text)
        .bind(SUBJECT)
        .bind(&attribute)
        .bind(&pin.source_message_id)
        .bind(&pin.conversation_id)
        .bind(&now)
        .bind(instructed_at.to_rfc3339())
        .bind(&newer)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.stored_pin(&id).await?.ok_or_else(not_found)
    }

    /// Active pins, oldest first.
    pub async fn active(&self) -> Result<Vec<PinnedInstruction>> {
        let sql = format!(
            "SELECT {COLUMNS} FROM pinned_instructions WHERE {ACTIVE} \
             ORDER BY created_at, rowid"
        );
        sqlx::query(&sql)
            .fetch_all(self.pool.as_ref())
            .await?
            .iter()
            .map(map_row)
            .collect()
    }

    /// The pins delivered to a context: newest first, each whole while the budget lasts;
    /// oldest first.
    pub async fn delivered(&self) -> Result<Vec<PinnedInstruction>> {
        let mut candidates = self.active().await?;
        candidates.reverse();
        let mut left = self.budget_chars;
        let mut kept: HashSet<String> = HashSet::new();
        for pin in &candidates {
            let size = pin.text.chars().count();
            if size <= left {
                left -= size;
                kept.insert(pin.id.clone());
            }
        }
        candidates.retain(|pin| kept.contains(&pin.id));
        candidates.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        Ok(candidates)
    }

    /// The pinned-instruction section a context receives; `None` without pins.
    pub async fn section(&self) -> Result<Option<String>> {
        Ok(render(&self.delivered().await?))
    }

    /// The body delivered; `None` when nothing is pinned or the store cannot be read, so a
    /// brief or turn goes ahead without its pins.
    pub async fn brief(&self) -> Option<String> {
        self.section().await.unwrap_or_else(|error| {
            tracing::warn!("pinned instructions: {error}");
            None
        })
    }

    /// Registry attributes Jev may choose for a pin: those already pinned first, so a newer
    /// instruction can find the one it replaces.
    pub async fn attribute_options(&self) -> Result<Vec<(String, String)>> {
        Ok(sqlx::query_as(&format!(
            "SELECT a.name, a.description FROM claim_attributes a \
             ORDER BY EXISTS(SELECT 1 FROM pinned_instructions p WHERE p.attribute=a.name \
               AND p.{ACTIVE}) DESC, a.name LIMIT ?1"
        ))
        .bind(MAX_ATTRIBUTE_OPTIONS)
        .fetch_all(self.pool.as_ref())
        .await?)
    }

    /// The attribute `text` sets: Jev's choice among the registry, else one named from `text`.
    pub async fn classify_attribute(&self, jev: Option<&JevClient>, text: &str) -> String {
        if let Some(jev) = jev {
            match self.attribute_options().await {
                Ok(options) => match jev.attribute_choice(text, &options).await {
                    Ok(Some(attribute)) => return attribute,
                    Ok(None) => {}
                    Err(error) => tracing::warn!(%error, "Jev could not name a pin's attribute"),
                },
                Err(error) => tracing::warn!(%error, "claim attributes unavailable"),
            }
        }
        fallback_attribute(text)
    }

    fn checked_text(&self, text: &str) -> Result<String> {
        let text = text.trim();
        if text.is_empty() {
            return Err(AppError::Validation(
                "A pinned instruction needs text.".into(),
            ));
        }
        if text.chars().count() > self.budget_chars {
            return Err(AppError::Validation(format!(
                "A pinned instruction can be at most {} characters.",
                self.budget_chars
            )));
        }
        Ok(text.to_owned())
    }

    async fn by_source(&self, source: &str) -> Result<Option<PinnedInstruction>> {
        sqlx::query(&format!(
            "SELECT {COLUMNS} FROM pinned_instructions WHERE source_message_id=?1"
        ))
        .bind(source)
        .fetch_optional(self.pool.as_ref())
        .await?
        .as_ref()
        .map(map_row)
        .transpose()
    }

    async fn stored_pin(&self, id: &str) -> Result<Option<PinnedInstruction>> {
        sqlx::query(&format!(
            "SELECT {COLUMNS} FROM pinned_instructions WHERE id=?1"
        ))
        .bind(id)
        .fetch_optional(self.pool.as_ref())
        .await?
        .as_ref()
        .map(map_row)
        .transpose()
    }
}

/// A pin as the dream changelog keeps it before a change, so an undo can restore it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PinSnapshot {
    pub id: String,
    pub text: String,
    /// The user's own words, before any rephrase by the Dreamer.
    pub original_text: String,
    pub attribute: String,
    pub superseded_by: Option<String>,
    pub removed_at: Option<String>,
    pub deleted_at: Option<String>,
    /// Changes with every write, so an undo refuses a pin that moved on since.
    pub updated_at: String,
}

/// Pin `id` in any state, read in `tx`.
pub(crate) async fn snapshot_in(tx: &mut sqlx::SqliteConnection, id: &str) -> Result<PinSnapshot> {
    let row: Option<SqliteRow> = sqlx::query(
        "SELECT id,text,COALESCE(original_text,text) AS original_text,attribute,superseded_by,\
         removed_at,deleted_at,updated_at FROM pinned_instructions WHERE id=?1",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let row = row.ok_or_else(not_found)?;
    Ok(PinSnapshot {
        id: row.try_get("id")?,
        text: row.try_get("text")?,
        original_text: row.try_get("original_text")?,
        attribute: row.try_get("attribute")?,
        superseded_by: row.try_get("superseded_by")?,
        removed_at: row.try_get("removed_at")?,
        deleted_at: row.try_get("deleted_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

/// Every active pin as the Dreamer sees it, oldest first.
pub(crate) async fn active_snapshots(pool: &SqlitePool) -> Result<Vec<PinSnapshot>> {
    let mut connection = pool.acquire().await?;
    let ids: Vec<String> = sqlx::query_scalar(&format!(
        "SELECT id FROM pinned_instructions WHERE {ACTIVE} ORDER BY created_at, rowid"
    ))
    .fetch_all(&mut *connection)
    .await?;
    let mut pins = Vec::with_capacity(ids.len());
    for id in ids {
        pins.push(snapshot_in(&mut connection, &id).await?);
    }
    Ok(pins)
}

impl PinSnapshot {
    pub fn is_active(&self) -> bool {
        self.superseded_by.is_none() && self.removed_at.is_none()
    }
}

/// How the Dreamer changes active pins.
pub(crate) enum PinEdit<'a> {
    /// New wording for one pin.
    Rephrase { text: &'a str },
    /// The pin stops being delivered and stays readable.
    Retire,
    /// The pin stops being delivered and its text leaves the table; the changelog keeps it.
    Delete,
}

/// Applies `edit` to active pin `first` in `tx`; the snapshot is what it was before.
pub(crate) async fn edit_in(
    tx: &mut sqlx::SqliteConnection,
    first: &PinSnapshot,
    edit: PinEdit<'_>,
) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    let (set, text, original) = match edit {
        PinEdit::Rephrase { text } => (
            "text=?3, original_text=?4",
            text.to_owned(),
            first.original_text.clone(),
        ),
        PinEdit::Retire => (
            "removed_at=?2, text=?3, original_text=?4",
            first.text.clone(),
            first.original_text.clone(),
        ),
        PinEdit::Delete => (
            "removed_at=?2, deleted_at=?2, text=?3, original_text=?4",
            String::new(),
            String::new(),
        ),
    };
    let changed = sqlx::query(&format!(
        "UPDATE pinned_instructions SET {set}, updated_at=?2 WHERE id=?1 AND {ACTIVE}"
    ))
    .bind(&first.id)
    .bind(&now)
    .bind(&text)
    .bind(&original)
    .execute(&mut *tx)
    .await?;
    if changed.rows_affected() == 0 {
        return Err(AppError::Conflict(format!(
            "pin {} is not active",
            first.id
        )));
    }
    Ok(())
}

/// Writes `before` back over pin `before.id` when it is still at `version`; refuses when it
/// moved on since, or when another pin is active on its key now.
pub(crate) async fn restore_in(
    tx: &mut sqlx::SqliteConnection,
    before: &PinSnapshot,
    version: &str,
) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    let restored = sqlx::query(
        "UPDATE pinned_instructions SET text=?2, original_text=?3, superseded_by=?4, \
         removed_at=?5, deleted_at=?6, updated_at=?7 WHERE id=?1 AND updated_at=?8",
    )
    .bind(&before.id)
    .bind(&before.text)
    .bind(&before.original_text)
    .bind(&before.superseded_by)
    .bind(&before.removed_at)
    .bind(&before.deleted_at)
    .bind(&now)
    .bind(version)
    .execute(&mut *tx)
    .await;
    match restored {
        Ok(done) if done.rows_affected() == 1 => Ok(()),
        Ok(_) => Err(AppError::Conflict(format!(
            "pin {} changed since this change; undo would overwrite it",
            before.id
        ))),
        Err(sqlx::Error::Database(error)) if error.is_unique_violation() => {
            Err(AppError::Conflict(format!(
                "another pinned instruction is active on \"{}\" now",
                before.attribute
            )))
        }
        Err(error) => Err(error.into()),
    }
}

/// The heading pinned instructions go under, in a brief and in Main's prompt.
pub const TITLE: &str = "Pinned instructions";

/// `body` under its `## Pinned instructions` heading.
pub fn titled(body: &str) -> String {
    format!("## {TITLE}\n\n{body}")
}

/// The body listing `pins`.
pub fn render(pins: &[PinnedInstruction]) -> Option<String> {
    if pins.is_empty() {
        return None;
    }
    let lines: Vec<String> = pins
        .iter()
        .map(|pin| format!("- {}", pin.text.replace('\n', "\n  ")))
        .collect();
    Some(format!(
        "The user gave these instructions. Follow them until the user changes them.\n\n{}",
        lines.join("\n")
    ))
}

/// Lower-case words separated by single spaces.
fn normalize(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// An attribute for a pin no registry attribute fits: the first words of `text` and a digest
/// of all of it, so only the same instruction gets the same key.
fn fallback_attribute(text: &str) -> String {
    let words: Vec<String> = text
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .take(FALLBACK_ATTRIBUTE_WORDS)
        .map(str::to_lowercase)
        .collect();
    let digest = Sha256::digest(normalize(text).as_bytes());
    let suffix: String = digest[..FALLBACK_DIGEST_BYTES]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let prefix = if words.is_empty() {
        "instruction".to_owned()
    } else {
        words.join(" ")
    };
    let room = MAX_ATTRIBUTE_CHARS - suffix.len() - 1;
    let prefix: String = prefix.chars().take(room).collect();
    format!("{} {suffix}", prefix.trim_end())
}

/// The registry attribute `name` or one of its aliases names, if either is registered.
pub(crate) async fn registered_attribute<'e>(
    executor: impl sqlx::SqliteExecutor<'e>,
    name: &str,
) -> Result<Option<String>> {
    Ok(sqlx::query_scalar(
        "SELECT name FROM claim_attributes WHERE name=?1 \
         UNION ALL SELECT attribute FROM claim_attribute_aliases WHERE alias=?1 LIMIT 1",
    )
    .bind(normalize(name))
    .fetch_optional(executor)
    .await?)
}

/// The registry attribute `name` or one of its aliases names; an unknown name is registered.
async fn resolve_attribute(
    tx: &mut sqlx::SqliteConnection,
    name: &str,
    text: &str,
) -> Result<String> {
    let mut name = normalize(name);
    if name.is_empty() {
        name = fallback_attribute(text);
    }
    if name.chars().count() > MAX_ATTRIBUTE_CHARS {
        return Err(AppError::Validation(format!(
            "An attribute can be at most {MAX_ATTRIBUTE_CHARS} characters."
        )));
    }
    if let Some(known) = registered_attribute(&mut *tx, &name).await? {
        return Ok(known);
    }
    sqlx::query("INSERT INTO claim_attributes (name, description, created_at) VALUES (?1,?2,?3)")
        .bind(&name)
        .bind(text)
        .bind(Utc::now().to_rfc3339())
        .execute(&mut *tx)
        .await?;
    Ok(name)
}

fn not_found() -> AppError {
    AppError::NotFound("pinned instruction not found".into())
}

fn map_row(row: &SqliteRow) -> Result<PinnedInstruction> {
    Ok(PinnedInstruction {
        id: row.try_get("id")?,
        text: row.try_get("text")?,
        subject: row.try_get("subject")?,
        attribute: row.try_get("attribute")?,
        conversation_id: row.try_get("conversation_id")?,
        source_message_id: row.try_get("source_message_id")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
        superseded_by: row.try_get("superseded_by")?,
    })
}
