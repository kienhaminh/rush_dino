//! Operator-pinned instructions, scoped to the team or an individual bot. Active pins
//! supersede older pins only on the same scope and claim key. Dreaming maintains team pins;
//! personal pins are excluded from its input, edits, and undo to keep them private.
//! Original words and Dreaming changes remain available to the operator.

use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{sqlite::SqliteRow, Row, SqlitePool};
use uuid::Uuid;

use rushdino_common::{prompt, AppError, Result};

/// Characters of pin text delivered to one context when the configuration names no budget.
pub const DEFAULT_BUDGET_CHARS: usize = 2000;
const SUBJECT: &str = "user";
const MAX_ATTRIBUTE_CHARS: usize = 80;
const FALLBACK_ATTRIBUTE_WORDS: usize = 6;
const FALLBACK_DIGEST_BYTES: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PinnedInstruction {
    pub id: String,
    pub text: String,
    /// Explicitly applies across topics within the authorized scope.
    pub always_apply: bool,
    pub subject: String,
    pub attribute: String,
    pub scope_owner: String,
    pub source_bot_id: Option<String>,
    pub conversation_id: Option<String>,
    pub source_message_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    /// The pin that replaced it; `None` while it is active or once removed. A pin is created
    /// already superseded when one on its key was given later.
    pub superseded_by: Option<String>,
    pub removed_at: Option<String>,
}

impl PinnedInstruction {
    /// A digest-shaped project ID alone is insufficient evidence that a
    /// label was generated. Match the complete key derived from this text.
    fn topic(&self) -> &str {
        if self.attribute == fallback_attribute(&self.text) {
            ""
        } else {
            &self.attribute
        }
    }
}

/// A pin to create. `attribute` is any registry name or alias; a new name is registered.
#[derive(Debug, Clone, Default)]
pub struct NewPin {
    pub text: String,
    /// Omission inherits the target on replacement and defaults to topical on creation.
    pub always_apply: Option<bool>,
    pub attribute: String,
    /// The user message that carried the instruction; creating twice from it adds nothing.
    pub source_message_id: Option<String>,
    pub conversation_id: Option<String>,
    /// When the user gave the instruction; now when unset.
    pub instructed_at: Option<DateTime<Utc>>,
}

/// Scope of an operator instruction. Personal pins belong to the authoring bot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinScope {
    Team,
    Personal(String),
}

/// Source already authenticated as a direct operator message by the caller.
#[derive(Debug, Clone)]
pub struct TrustedPinSource {
    pub bot_id: String,
    pub message_id: String,
    pub conversation_id: String,
}

#[derive(Clone)]
pub struct PinnedInstructions {
    pool: Arc<SqlitePool>,
    budget_chars: usize,
}

const COLUMNS: &str = "id,text,always_apply,subject,attribute,scope_owner,source_bot_id,conversation_id,COALESCE(operator_message_id,source_message_id) AS source_message_id,\
                       created_at,updated_at,superseded_by,removed_at";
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
        self.create_inner(pin, "", None, None).await
    }

    /// Creates a scoped pin from a caller-validated direct operator message.
    pub async fn create_scoped(
        &self,
        pin: NewPin,
        source: TrustedPinSource,
        scope: PinScope,
    ) -> Result<PinnedInstruction> {
        self.create_scoped_target(pin, source, scope, None).await
    }

    /// Replace one active personal pin using a newly authenticated operator message.
    pub async fn replace_personal(
        &self,
        pin: NewPin,
        source: TrustedPinSource,
        target_id: &str,
    ) -> Result<PinnedInstruction> {
        let owner = source.bot_id.clone();
        self.create_scoped_target(pin, source, PinScope::Personal(owner), Some(target_id))
            .await
    }

    async fn create_scoped_target(
        &self,
        mut pin: NewPin,
        source: TrustedPinSource,
        scope: PinScope,
        target_id: Option<&str>,
    ) -> Result<PinnedInstruction> {
        if source.bot_id.trim().is_empty()
            || source.message_id.trim().is_empty()
            || source.conversation_id.trim().is_empty()
        {
            return Err(AppError::Validation(
                "A trusted pin source needs a bot, message, and conversation.".into(),
            ));
        }
        let owner = match scope {
            PinScope::Team => String::new(),
            PinScope::Personal(owner) if owner == source.bot_id => owner,
            PinScope::Personal(_) => {
                return Err(AppError::Validation(
                    "Personal pins must belong to the source bot.".into(),
                ))
            }
        };
        let text = self.checked_text(&pin.text)?;
        let mut digest = Sha256::new();
        for part in [&source.conversation_id, &source.message_id, &owner, &text] {
            digest.update((part.len() as u64).to_be_bytes());
            digest.update(part.as_bytes());
        }
        if let Some(target) = target_id {
            digest.update((target.len() as u64).to_be_bytes());
            digest.update(target.as_bytes());
        }
        let dedupe = format!("{:x}", digest.finalize());
        pin.source_message_id = None;
        pin.conversation_id = Some(source.conversation_id);
        self.create_inner(
            pin,
            &owner,
            Some((&source.message_id, &dedupe, &source.bot_id)),
            target_id,
        )
        .await
    }

    async fn create_inner(
        &self,
        pin: NewPin,
        owner: &str,
        scoped_source: Option<(&str, &str, &str)>,
        target_id: Option<&str>,
    ) -> Result<PinnedInstruction> {
        let text = self.checked_text(&pin.text)?;
        let instructed_at = pin.instructed_at.unwrap_or_else(Utc::now);
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if let Some((_, dedupe, _)) = scoped_source {
            if let Some(row) = sqlx::query(&format!(
                "SELECT {COLUMNS} FROM pinned_instructions WHERE scoped_dedupe_key=?1"
            ))
            .bind(dedupe)
            .fetch_optional(&mut *tx)
            .await?
            {
                return map_row(&row);
            }
        } else if let Some(source) = &pin.source_message_id {
            if let Some(row) = sqlx::query(&format!(
                "SELECT {COLUMNS} FROM pinned_instructions WHERE source_message_id=?1"
            ))
            .bind(source)
            .fetch_optional(&mut *tx)
            .await?
            {
                return map_row(&row);
            }
        }
        let mut always_apply = pin.always_apply;
        let attribute = if let Some(target_id) = target_id {
            let row = sqlx::query(&format!(
                "SELECT attribute, text, always_apply, COALESCE(instructed_at, created_at) AS given FROM pinned_instructions WHERE id=?1 AND scope_owner=?2 AND {ACTIVE}"
            ))
            .bind(target_id).bind(owner).fetch_optional(&mut *tx).await?
            .ok_or_else(not_found)?;
            let given: String = row.try_get("given")?;
            if DateTime::parse_from_rfc3339(&given)
                .map_err(|_| AppError::Validation("Invalid pin timestamp".into()))?
                > instructed_at
            {
                return Err(AppError::Validation(
                    "Replacement source predates the active pin".into(),
                ));
            }
            always_apply.get_or_insert(row.try_get("always_apply")?);
            let previous: String = row.try_get("attribute")?;
            if previous == fallback_attribute(row.try_get("text")?) {
                resolve_attribute(&mut tx, &pin.attribute, &text).await?
            } else {
                previous
            }
        } else {
            resolve_attribute(&mut tx, &pin.attribute, &text).await?
        };
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        let on_key: Vec<(String, String, bool)> = sqlx::query_as(&format!(
            "SELECT id, COALESCE(instructed_at, created_at), ({ACTIVE}) FROM pinned_instructions \
             WHERE subject=?1 AND attribute=?2 AND scope_owner=?3"
        ))
        .bind(SUBJECT)
        .bind(&attribute)
        .bind(owner)
        .fetch_all(&mut *tx)
        .await?;
        // An edit may move a generated key. It may only supersede the
        // requested row, never an existing instruction at the destination.
        if let Some(target) = target_id {
            if on_key.iter().any(|(id, _, active)| *active && id != target) {
                return Err(AppError::Conflict(
                    "Another active instruction already uses this topic".into(),
                ));
            }
        }
        let newer = on_key
            .into_iter()
            .filter_map(|(id, given, _)| Some((DateTime::parse_from_rfc3339(&given).ok()?, id)))
            .filter(|(given, _)| *given > instructed_at)
            .max()
            .map(|(_, newer)| newer);
        if newer.is_none() {
            sqlx::query(&format!(
                "UPDATE pinned_instructions SET superseded_by=?1, updated_at=?2 \
                 WHERE subject=?3 AND scope_owner=?5 AND {ACTIVE} \
                 AND ((?6 IS NULL AND attribute=?4) OR id=?6)"
            ))
            .bind(&id)
            .bind(&now)
            .bind(SUBJECT)
            .bind(&attribute)
            .bind(owner)
            .bind(target_id)
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query(
            "INSERT INTO pinned_instructions \
             (id,text,subject,attribute,source_message_id,conversation_id,created_at,\
              updated_at,instructed_at,superseded_by,original_text,scope_owner,operator_message_id,scoped_dedupe_key,source_bot_id,always_apply) \
             VALUES (?1,?2,?3,?4,?5,?6,?7,?7,?8,?9,?2,?10,?11,?12,?13,?14)",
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
        .bind(owner)
        .bind(scoped_source.map(|s| s.0))
        .bind(scoped_source.map(|s| s.1))
        .bind(scoped_source.map(|s| s.2))
        .bind(always_apply.unwrap_or(false))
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

    /// Remove only the selected active personal pin; superseded rows remain inactive.
    pub async fn forget_personal(
        &self,
        bot_id: &str,
        id: &str,
        requested_at: DateTime<Utc>,
    ) -> Result<()> {
        if bot_id.trim().is_empty() {
            return Err(not_found());
        }
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let given: String = sqlx::query_scalar(&format!("SELECT COALESCE(instructed_at, created_at) FROM pinned_instructions WHERE id=?1 AND scope_owner=?2 AND {ACTIVE}"))
            .bind(id).bind(bot_id).fetch_optional(&mut *tx).await?.ok_or_else(not_found)?;
        if DateTime::parse_from_rfc3339(&given)
            .map_err(|_| AppError::Validation("Invalid pin timestamp".into()))?
            > requested_at
        {
            return Err(AppError::Validation(
                "Forget request predates the active pin".into(),
            ));
        }
        let now = Utc::now().to_rfc3339();
        sqlx::query(&format!("UPDATE pinned_instructions SET removed_at=?1, updated_at=?1 WHERE id=?2 AND scope_owner=?3 AND {ACTIVE}"))
            .bind(now).bind(id).bind(bot_id).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Standing pins that fit even without a topical query.
    pub async fn delivered_for(&self, bot_id: &str) -> Result<Vec<PinnedInstruction>> {
        self.applicable_for(bot_id, "").await
    }

    /// Standing directions have first claim on the budget. Select topical
    /// pins independently of lessons, locally, after checking ownership.
    pub async fn applicable_for(
        &self,
        bot_id: &str,
        query: &str,
    ) -> Result<Vec<PinnedInstruction>> {
        use super::unified::{recall_query, topical_score, words};

        let mut tx = self.pool.begin().await?;
        let scope = format!("{ACTIVE} AND deleted_at IS NULL AND scope_owner IN ('',?1)");
        let mut left = self.budget_chars;
        let mut selected = Vec::new();
        for row in sqlx::query(&format!(
            "SELECT {COLUMNS} FROM pinned_instructions WHERE {scope} AND always_apply=1
             ORDER BY created_at DESC, rowid DESC"
        ))
        .bind(bot_id)
        .fetch_all(&mut *tx)
        .await?
        {
            let pin = map_row(&row)?;
            if let Some(remaining) = left.checked_sub(pin.text.chars().count()) {
                left = remaining;
                selected.push(pin);
            }
        }
        selected.reverse();
        if left == 0 {
            return Ok(selected);
        }
        let Some(expression) =
            super::derived_records::build_fts5_match_expression(&recall_query(query))
        else {
            return Ok(selected);
        };
        let request = words(query);
        let mut matches = Vec::new();
        for row in sqlx::query(&format!(
            "SELECT {COLUMNS} FROM pinned_instructions
             JOIN (SELECT rowid AS hit, rank AS score FROM pinned_instructions_fts
                   WHERE pinned_instructions_fts MATCH ?2) ON hit=pinned_instructions.rowid
             WHERE {scope} AND always_apply=0
             ORDER BY score, created_at DESC, id LIMIT 32"
        ))
        .bind(bot_id)
        .bind(expression)
        .fetch_all(&mut *tx)
        .await?
        {
            let pin = map_row(&row)?;
            let topic = pin.topic();
            let mut score = topical_score(&request, topic, &pin.text);
            // Legacy response categories describe a property, not a subject.
            // Require a longer phrase before using the body for those labels.
            if score == 0
                && matches!(
                    topic,
                    "response formatting"
                        | "response language"
                        | "response length"
                        | "response tone"
                )
            {
                let body_score = topical_score(&request, "", &pin.text);
                if body_score >= 3 {
                    score = body_score;
                }
            }
            if score > 0 {
                matches.push((score, pin));
            }
        }
        matches.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
        selected.extend(
            matches
                .into_iter()
                .filter_map(|(_, pin)| {
                    left = left.checked_sub(pin.text.chars().count())?;
                    Some(pin)
                })
                .take(3),
        );
        Ok(selected)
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
pub async fn snapshot_in(tx: &mut sqlx::SqliteConnection, id: &str) -> Result<PinSnapshot> {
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
pub async fn active_snapshots(pool: &SqlitePool) -> Result<Vec<PinSnapshot>> {
    let mut connection = pool.acquire().await?;
    let ids: Vec<String> = sqlx::query_scalar(&format!(
        "SELECT id FROM pinned_instructions WHERE {ACTIVE} AND scope_owner='' ORDER BY created_at, rowid"
    ))
    .fetch_all(&mut *connection)
    .await?;
    let mut pins = Vec::with_capacity(ids.len());
    for id in ids {
        pins.push(snapshot_in(&mut connection, &id).await?);
    }
    Ok(pins)
}

/// How the Dreamer changes active pins.
pub enum PinEdit<'a> {
    /// New wording for one pin.
    Rephrase { text: &'a str },
    /// The pin stops being delivered and stays readable.
    Retire,
    /// The pin stops being delivered and its text leaves the table; the changelog keeps it.
    Delete,
}

/// Applies `edit` to active pin `first` in `tx`; the snapshot is what it was before.
pub async fn edit_in(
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
        "UPDATE pinned_instructions SET {set}, updated_at=?2 WHERE id=?1 AND scope_owner='' AND {ACTIVE}"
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
pub async fn restore_in(
    tx: &mut sqlx::SqliteConnection,
    before: &PinSnapshot,
    version: &str,
) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    let restored = sqlx::query(
        "UPDATE pinned_instructions SET text=?2, original_text=?3, superseded_by=?4, \
         removed_at=?5, deleted_at=?6, updated_at=?7 WHERE id=?1 AND scope_owner='' AND updated_at=?8",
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
    Some(format!(prompt!(context.pins), lines(pins)))
}

/// The heading and instructions are already in the stable prompt when
/// standing pins are present. Avoid repeating their guidance in history.
pub(crate) fn topical_body(pins: &[PinnedInstruction], has_standing: bool) -> Option<String> {
    if has_standing {
        (!pins.is_empty()).then(|| titled(&lines(pins)))
    } else {
        render(pins).map(|body| titled(&body))
    }
}

fn lines(pins: &[PinnedInstruction]) -> String {
    let lines: Vec<String> = pins
        .iter()
        .map(|pin| {
            let audience = if pin.scope_owner.is_empty() {
                "Whole team"
            } else {
                "You only"
            };
            let topic = pin.topic();
            let text = pin.text.replace('\n', "\n  ");
            if pin.always_apply || topic.is_empty() {
                format!("- [{audience}] {text}")
            } else {
                format!("- [{audience}] [{}] {text}", serde_json::json!(topic))
            }
        })
        .collect();
    lines.join("\n")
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
pub async fn registered_attribute<'e>(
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
        always_apply: row.try_get("always_apply")?,
        subject: row.try_get("subject")?,
        attribute: row.try_get("attribute")?,
        scope_owner: row.try_get("scope_owner")?,
        source_bot_id: row.try_get("source_bot_id")?,
        conversation_id: row.try_get("conversation_id")?,
        source_message_id: row.try_get("source_message_id")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
        superseded_by: row.try_get("superseded_by")?,
        removed_at: row.try_get("removed_at")?,
    })
}

#[cfg(test)]
mod scoped_tests {
    use super::*;

    #[tokio::test]
    async fn replacing_an_unlabeled_pin_moves_only_the_target_to_its_new_topic() {
        let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
        let store = PinnedInstructions::new(pool, 2000);
        let source = |id: &str| TrustedPinSource {
            bot_id: "alice".into(),
            message_id: id.into(),
            conversation_id: "chat".into(),
        };
        let pin = |text: &str| NewPin {
            text: text.into(),
            ..Default::default()
        };
        let owner = PinScope::Personal("alice".into());
        let old = store
            .create_scoped(pin("Check video editing"), source("1"), owner.clone())
            .await
            .unwrap();
        let other = store
            .create_scoped(pin("Review payroll data"), source("2"), owner)
            .await
            .unwrap();
        assert!(matches!(
            store
                .replace_personal(pin(&other.text), source("3"), &old.id)
                .await,
            Err(AppError::Conflict(_))
        ));
        assert_eq!(store.active().await.unwrap().len(), 2);
        let new = store
            .replace_personal(pin("Check OTP login"), source("4"), &old.id)
            .await
            .unwrap();
        assert_eq!(new.attribute, fallback_attribute(&new.text));
        assert_eq!(
            store
                .stored_pin(&old.id)
                .await
                .unwrap()
                .unwrap()
                .superseded_by
                .as_ref(),
            Some(&new.id)
        );
        assert!(store
            .applicable_for("alice", "video editing")
            .await
            .unwrap()
            .is_empty());
        assert_eq!(
            store.applicable_for("alice", "OTP login").await.unwrap(),
            [new]
        );
        assert_eq!(
            store.applicable_for("alice", "payroll data").await.unwrap(),
            [other]
        );
    }

    #[tokio::test]
    async fn explicit_topics_gate_body_matches_and_generated_keys_use_the_text() {
        let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
        let store = PinnedInstructions::new(pool, 2000);
        for (attribute, text) in [
            ("Payroll", "Use red"),
            ("Project deadbeef", "Use red"),
            (
                "response formatting",
                "For quarterly revenue reports add a summary",
            ),
            (
                "",
                "Check the project timeline before starting video editing",
            ),
        ] {
            store
                .create(NewPin {
                    text: text.into(),
                    attribute: attribute.into(),
                    ..Default::default()
                })
                .await
                .unwrap();
        }
        assert!(store.delivered_for("").await.unwrap().is_empty());
        assert!(store
            .applicable_for("", "Use red for the logo")
            .await
            .unwrap()
            .is_empty());
        let legacy_format = store
            .applicable_for("", "Draft quarterly revenue reports")
            .await
            .unwrap();
        assert_eq!(legacy_format.len(), 1);
        assert_eq!(legacy_format[0].attribute, "response formatting");
        let payroll = store.applicable_for("", "Prepare payroll").await.unwrap();
        assert_eq!(payroll.len(), 1);
        assert_eq!(payroll[0].text, "Use red");
        assert!(render(&payroll).unwrap().contains("payroll"));
        let legacy = store
            .applicable_for("", "Plan video editing")
            .await
            .unwrap();
        assert_eq!(legacy.len(), 1);
        assert!(legacy[0].text.contains("video editing"));
        assert!(!render(&legacy).unwrap().contains(&legacy[0].attribute));
    }

    #[tokio::test]
    async fn standing_pins_take_priority_and_topical_pins_fit_whole() {
        let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
        let store = PinnedInstructions::new(pool.clone(), 2000);
        for (index, text) in ["Tiếng Việt", "một", "hai", "ba!", "bốn", "năm"]
            .into_iter()
            .enumerate()
        {
            store
                .create(NewPin {
                    text: text.into(),
                    attribute: format!("Đèn đỏ {index}"),
                    always_apply: Some(index == 0),
                    ..Default::default()
                })
                .await
                .unwrap();
        }
        let selected = store.applicable_for("", "den do").await.unwrap();
        assert_eq!(selected.len(), 4);
        assert_eq!(selected[0].text, "Tiếng Việt");
        let small = PinnedInstructions::new(pool, "Tiếng Việt".chars().count() + 2);
        assert_eq!(
            small.applicable_for("", "den do").await.unwrap(),
            &selected[..1]
        );
        assert_eq!(small.active().await.unwrap().len(), 6);
    }

    #[tokio::test]
    async fn scope_delivery_replacement_and_retry_are_isolated() {
        let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
        let store = PinnedInstructions::new(pool.clone(), 2000);
        let pin = |text: &str| NewPin {
            text: text.into(),
            attribute: "language".into(),
            always_apply: Some(true),
            ..Default::default()
        };
        let source = |bot: &str, message: &str| TrustedPinSource {
            bot_id: bot.into(),
            message_id: message.into(),
            conversation_id: format!("chat-{bot}"),
        };
        store.create(pin("Team original")).await.unwrap();
        let personal = store
            .create_scoped(
                pin("Private original"),
                source("alice", "m1"),
                PinScope::Personal("alice".into()),
            )
            .await
            .unwrap();
        let repeated = store
            .create_scoped(
                pin("Private original"),
                source("alice", "m1"),
                PinScope::Personal("alice".into()),
            )
            .await
            .unwrap();
        assert_eq!(personal.id, repeated.id);
        store
            .create_scoped(
                pin("Team replacement"),
                source("alice", "m1"),
                PinScope::Team,
            )
            .await
            .unwrap();
        let private_active = store
            .create_scoped(
                pin("Private replacement"),
                source("alice", "m1"),
                PinScope::Personal("alice".into()),
            )
            .await
            .unwrap();
        store
            .create_scoped(
                pin("Bob private"),
                source("bob", "m2"),
                PinScope::Personal("bob".into()),
            )
            .await
            .unwrap();
        let alice = render(&store.delivered_for("alice").await.unwrap()).unwrap();
        assert!(alice.contains("[Whole team] Team replacement"));
        assert!(alice.contains("[You only] Private replacement"));
        assert!(!alice.contains("original") && !alice.contains("Bob private"));
        let bob = render(&store.delivered_for("bob").await.unwrap()).unwrap();
        assert!(bob.contains("Team replacement") && bob.contains("Bob private"));
        assert!(!bob.contains("Private"));
        let team = render(&store.delivered_for("").await.unwrap()).unwrap();
        assert!(
            team.contains("Team replacement")
                && !team.contains("private")
                && !team.contains("Private")
        );
        let dream_pins = active_snapshots(&pool).await.unwrap();
        assert_eq!(dream_pins.len(), 1);
        assert_eq!(dream_pins[0].text, "Team replacement");
        // Even a stale or forged Dreaming change cannot edit or restore a personal row.
        let mut tx = pool.begin().await.unwrap();
        let snapshot = snapshot_in(&mut tx, &private_active.id).await.unwrap();
        assert!(edit_in(&mut tx, &snapshot, PinEdit::Retire).await.is_err());
        assert!(restore_in(&mut tx, &snapshot, &snapshot.updated_at)
            .await
            .is_err());
        tx.rollback().await.unwrap();
        assert!(store
            .create_scoped(
                pin("forged"),
                source("alice", "m3"),
                PinScope::Personal("bob".into())
            )
            .await
            .is_err());
    }
}
