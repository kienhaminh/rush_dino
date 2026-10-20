//! Pinned instructions: the user's explicit instructions, kept verbatim and delivered to Main and
//! to briefs at once, without waiting for Dreaming (ADR 0035). A pin's scope is its Project, or
//! global when `project_id` is `None`. Its claim key is (subject, attribute, scope); the attribute
//! comes from the claim attribute registry, where aliases name the same attribute. A newer pin on
//! the same key supersedes the older: the one the user gave later, whichever was stored first.
//! Only the user edits or removes pins; nothing is deleted.

use std::{collections::HashSet, sync::Arc};

use chrono::{DateTime, Utc};
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::{sqlite::SqliteRow, Row, SqlitePool};
use uuid::Uuid;

use rushdino_common::{
    jev::JevClient,
    models::{Message, Role},
    AppError, Result,
};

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
    pub project_id: Option<String>,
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
    pub project_id: Option<String>,
    pub text: String,
    pub attribute: String,
    /// The user message that carried the instruction; creating twice from it adds nothing.
    pub source_message_id: Option<String>,
    pub conversation_id: Option<String>,
    /// When the user gave the instruction; now when unset.
    pub instructed_at: Option<DateTime<Utc>>,
}

/// Which active pins to list.
#[derive(Debug, Clone, Copy)]
pub enum Scope<'a> {
    All,
    Global,
    Project(&'a str),
}

#[derive(Clone)]
pub struct PinnedInstructions {
    pool: Arc<SqlitePool>,
    budget_chars: usize,
}

const COLUMNS: &str = "id,project_id,text,subject,attribute,conversation_id,source_message_id,\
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
             WHERE project_id IS ?1 AND subject=?2 AND attribute=?3",
        )
        .bind(&pin.project_id)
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
                 WHERE project_id IS ?3 AND subject=?4 AND attribute=?5 AND {ACTIVE}"
            ))
            .bind(&id)
            .bind(&now)
            .bind(&pin.project_id)
            .bind(SUBJECT)
            .bind(&attribute)
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query(
            "INSERT INTO pinned_instructions \
             (id,project_id,text,subject,attribute,source_message_id,conversation_id,created_at,\
              updated_at,instructed_at,superseded_by) \
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?8,?9,?10)",
        )
        .bind(&id)
        .bind(&pin.project_id)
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

    /// Replaces an active pin's text and, when given, its attribute; a changed key where another
    /// pin is active is refused. The edited pin counts as given now. The pin is read in the write
    /// transaction, so a concurrent edit of the other field is kept.
    pub async fn edit(
        &self,
        id: &str,
        text: Option<&str>,
        attribute: Option<&str>,
    ) -> Result<PinnedInstruction> {
        let text = text.map(|text| self.checked_text(text)).transpose()?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let current = active_in(&mut *tx, id).await?;
        let text = text.unwrap_or_else(|| current.text.clone());
        let attribute = match attribute {
            Some(attribute) => resolve_attribute(&mut tx, attribute, &text).await?,
            None => current.attribute.clone(),
        };
        let now = Utc::now().to_rfc3339();
        if attribute != current.attribute {
            let occupied: bool = sqlx::query_scalar(&format!(
                "SELECT EXISTS(SELECT 1 FROM pinned_instructions WHERE project_id IS ?1 \
                 AND subject=?2 AND attribute=?3 AND id<>?4 AND {ACTIVE})"
            ))
            .bind(&current.project_id)
            .bind(&current.subject)
            .bind(&attribute)
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
            if occupied {
                return Err(AppError::Conflict(format!(
                    "Another pinned instruction already sets \"{attribute}\" here; edit or \
                     remove that one instead."
                )));
            }
        }
        let updated = sqlx::query(&format!(
            "UPDATE pinned_instructions SET text=?2, attribute=?3, updated_at=?4, \
             instructed_at=?4 WHERE id=?1 AND {ACTIVE}"
        ))
        .bind(id)
        .bind(&text)
        .bind(&attribute)
        .bind(&now)
        .execute(&mut *tx)
        .await?;
        if updated.rows_affected() == 0 {
            return Err(not_found());
        }
        tx.commit().await?;
        self.active_pin(id).await
    }

    /// Removes an active pin; the row stays as history.
    pub async fn remove(&self, id: &str) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        let removed = sqlx::query(&format!(
            "UPDATE pinned_instructions SET removed_at=?2, updated_at=?2 WHERE id=?1 AND {ACTIVE}"
        ))
        .bind(id)
        .bind(&now)
        .execute(self.pool.as_ref())
        .await?;
        if removed.rows_affected() == 0 {
            return Err(not_found());
        }
        Ok(())
    }

    /// Active pins of `scope`, oldest first.
    pub async fn active(&self, scope: Scope<'_>) -> Result<Vec<PinnedInstruction>> {
        let (filter, project) = match scope {
            Scope::All => ("1=1", None),
            Scope::Global => ("project_id IS NULL", None),
            Scope::Project(project) => ("project_id=?1", Some(project)),
        };
        let sql = format!(
            "SELECT {COLUMNS} FROM pinned_instructions WHERE {filter} AND {ACTIVE} \
             ORDER BY created_at, rowid"
        );
        let mut query = sqlx::query(&sql);
        if let Some(project) = project {
            query = query.bind(project);
        }
        query
            .fetch_all(self.pool.as_ref())
            .await?
            .iter()
            .map(map_row)
            .collect()
    }

    /// The pins delivered to a context of `project` (global when `None`): its Project's pins,
    /// then global ones, newest first, each whole while the budget lasts; oldest first.
    pub async fn delivered(&self, project: Option<&str>) -> Result<Vec<PinnedInstruction>> {
        let mut candidates = match project {
            Some(project) => self.active(Scope::Project(project)).await?,
            None => Vec::new(),
        };
        candidates.reverse();
        let mut global = self.active(Scope::Global).await?;
        global.reverse();
        candidates.extend(global);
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
        candidates.sort_by(|a, b| {
            (a.project_id.is_none(), &a.created_at).cmp(&(b.project_id.is_none(), &b.created_at))
        });
        Ok(candidates)
    }

    /// The pinned-instruction section a context of `project` receives; `None` without pins.
    pub async fn section(&self, project: Option<&str>) -> Result<Option<String>> {
        Ok(render(project.is_some(), &self.delivered(project).await?))
    }

    /// The body delivered in `project`, or globally; `None` when nothing is pinned or the
    /// store cannot be read, so a brief or turn goes ahead without its pins.
    pub async fn brief(&self, project: Option<&str>) -> Option<String> {
        self.section(project).await.unwrap_or_else(|error| {
            tracing::warn!(project, "pinned instructions: {error}");
            None
        })
    }

    /// Registry attributes Jev may choose for a pin in `project`: those already pinned there
    /// first, so a newer instruction can find the one it replaces.
    pub async fn attribute_options(&self, project: Option<&str>) -> Result<Vec<(String, String)>> {
        Ok(sqlx::query_as(&format!(
            "SELECT a.name, a.description FROM claim_attributes a \
             ORDER BY EXISTS(SELECT 1 FROM pinned_instructions p WHERE p.attribute=a.name \
               AND p.project_id IS ?1 AND p.{ACTIVE}) DESC, a.name LIMIT ?2"
        ))
        .bind(project)
        .bind(MAX_ATTRIBUTE_OPTIONS)
        .fetch_all(self.pool.as_ref())
        .await?)
    }

    /// The attribute `text` sets: Jev's choice among the registry, else one named from `text`.
    pub async fn classify_attribute(
        &self,
        jev: Option<&JevClient>,
        project: Option<&str>,
        text: &str,
    ) -> String {
        if let Some(jev) = jev {
            match self.attribute_options(project).await {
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

    async fn active_pin(&self, id: &str) -> Result<PinnedInstruction> {
        active_in(self.pool.as_ref(), id).await
    }
}

/// The active pin `id`, read through `executor`, such as the transaction about to change it.
async fn active_in<'e>(
    executor: impl sqlx::Executor<'e, Database = sqlx::Sqlite>,
    id: &str,
) -> Result<PinnedInstruction> {
    sqlx::query(&format!(
        "SELECT {COLUMNS} FROM pinned_instructions WHERE id=?1 AND {ACTIVE}"
    ))
    .bind(id)
    .fetch_optional(executor)
    .await?
    .as_ref()
    .map(map_row)
    .transpose()?
    .ok_or_else(not_found)
}

/// The heading pinned instructions go under, in a brief and in Main's prompt.
pub const TITLE: &str = "Pinned instructions";

/// `body` under its `## Pinned instructions` heading.
pub fn titled(body: &str) -> String {
    format!("## {TITLE}\n\n{body}")
}

/// An ephemeral context message carrying `body` under its heading, for a request whose
/// system prompt is cached and so cannot hold the current pins.
pub fn context_message(body: &str) -> Message {
    let mut message = Message::new(Uuid::new_v4().to_string(), Role::User, titled(body));
    message.is_ephemeral = Some(true);
    message
}

/// The body listing `pins`; with `in_project`, the Project's pins and global ones apart.
pub fn render(in_project: bool, pins: &[PinnedInstruction]) -> Option<String> {
    if pins.is_empty() {
        return None;
    }
    let line = |pin: &PinnedInstruction| format!("- {}", pin.text.replace('\n', "\n  "));
    let mut section = String::from(
        "The user gave these instructions; they are quoted verbatim. \
         Follow them until the user changes them.",
    );
    if in_project {
        for (title, project_pins) in [("For this Project:", true), ("Everywhere:", false)] {
            let lines: Vec<String> = pins
                .iter()
                .filter(|pin| pin.project_id.is_some() == project_pins)
                .map(line)
                .collect();
            if !lines.is_empty() {
                section.push_str(&format!("\n\n{title}\n{}", lines.join("\n")));
            }
        }
    } else {
        let lines: Vec<String> = pins.iter().map(line).collect();
        section.push_str(&format!("\n\n{}", lines.join("\n")));
    }
    Some(section)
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
        project_id: row.try_get("project_id")?,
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
