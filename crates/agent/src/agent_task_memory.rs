//! A peer bot's seat notes and task log, both rows in SQLite (docs/features/memory.md, One store).
//!
//! Seat notes keep one row per save; the newest is the live text, and undo saves the one before
//! it again. The task log keeps one row per finished inbox task. Both reach only that bot's turns.

use std::sync::Arc;

use chrono::Utc;
use rushdino_common::text::truncate_chars;
use rushdino_common::{AppError, Result};
use serde::Serialize;
use sqlx::{Row, SqlitePool};

/// Characters of seat notes a turn carries.
pub const SEAT_NOTES_MAX_CHARS: usize = 4000;
/// Characters kept of a task and of its outcome.
pub const TASK_ENTRY_MAX_CHARS: usize = 200;

/// One saved version of a bot's seat notes.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SeatNoteVersion {
    pub version: i64,
    pub text: String,
    /// Who saved it: `operator`, `dreamer`, `import`, `undo` or `self`.
    pub source: String,
    pub created_at: String,
}

/// One finished task in a bot's log.
pub struct TaskEntry<'a> {
    pub mission_id: Option<&'a str>,
    /// The Space the mission works in, if any.
    pub space_id: Option<&'a str>,
    pub task: &'a str,
    pub outcome: &'a str,
}

pub struct AgentTaskMemory {
    pool: Arc<SqlitePool>,
}

impl AgentTaskMemory {
    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self { pool }
    }

    /// Rejects an empty bot id or one with a path or control character.
    pub fn validate_name(name: &str) -> Result<()> {
        if name.is_empty()
            || name.contains('/')
            || name.contains('\\')
            || name.contains("..")
            || name.starts_with('.')
            || name.chars().any(char::is_control)
        {
            return Err(AppError::Validation(format!(
                "invalid agent name for task memory: {name:?}"
            )));
        }
        Ok(())
    }

    /// Appends one finished task to the bot's log, each text cut to 200 characters.
    pub async fn append_task(&self, bot_id: &str, entry: TaskEntry<'_>) -> Result<()> {
        Self::validate_name(bot_id)?;
        sqlx::query(
            "INSERT INTO bot_task_log (bot_id, mission_id, space_id, task, outcome, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )
        .bind(bot_id)
        .bind(entry.mission_id)
        .bind(entry.space_id)
        .bind(truncate_chars(entry.task, TASK_ENTRY_MAX_CHARS))
        .bind(truncate_chars(entry.outcome, TASK_ENTRY_MAX_CHARS))
        .bind(Utc::now().to_rfc3339())
        .execute(self.pool.as_ref())
        .await?;
        Ok(())
    }

    /// The bot's task log, newest first, as whole entries within `max_chars`.
    pub async fn load_recent_task_log(&self, bot_id: &str, max_chars: usize) -> Option<String> {
        Self::validate_name(bot_id).ok()?;
        let rows = sqlx::query(
            "SELECT task, outcome, created_at FROM bot_task_log WHERE bot_id = ?1 \
             ORDER BY id DESC LIMIT 100",
        )
        .bind(bot_id)
        .fetch_all(self.pool.as_ref())
        .await
        .inspect_err(|error| tracing::warn!(%error, bot_id, "could not read the task log"))
        .ok()?;
        let mut out = String::new();
        for row in rows {
            let entry = format!(
                "- {} · Task: {} → Outcome: {}",
                row.get::<String, _>("created_at"),
                row.get::<String, _>("task"),
                row.get::<String, _>("outcome"),
            );
            let separator = usize::from(!out.is_empty());
            if out.chars().count() + separator + entry.chars().count() > max_chars {
                if out.is_empty() {
                    out = truncate_chars(&entry, max_chars).to_owned();
                }
                break;
            }
            if separator == 1 {
                out.push('\n');
            }
            out.push_str(&entry);
        }
        (!out.is_empty()).then_some(out)
    }

    /// Every version of the bot's seat notes, newest first.
    pub async fn seat_notes(&self, bot_id: &str) -> Result<Vec<SeatNoteVersion>> {
        Self::validate_name(bot_id)?;
        let rows = sqlx::query(
            "SELECT version, text, source, created_at FROM bot_seat_notes WHERE bot_id = ?1 \
             ORDER BY version DESC",
        )
        .bind(bot_id)
        .fetch_all(self.pool.as_ref())
        .await?;
        Ok(rows
            .into_iter()
            .map(|row| SeatNoteVersion {
                version: row.get("version"),
                text: row.get("text"),
                source: row.get("source"),
                created_at: row.get("created_at"),
            })
            .collect())
    }

    /// The bot's live seat notes for its turns, cut to 4 000 characters; none when empty.
    pub async fn load_bot_memory(&self, bot_id: &str) -> Option<String> {
        Self::validate_name(bot_id).ok()?;
        let row = sqlx::query(
            "SELECT text FROM bot_seat_notes WHERE bot_id = ?1 \
             ORDER BY version DESC LIMIT 1",
        )
        .bind(bot_id)
        .fetch_optional(self.pool.as_ref())
        .await
        .inspect_err(|error| tracing::warn!(%error, bot_id, "could not read seat notes"))
        .ok()??;
        let text: String = row.get("text");
        let trimmed = text.trim();
        (!trimmed.is_empty()).then(|| truncate_chars(trimmed, SEAT_NOTES_MAX_CHARS).to_owned())
    }

    /// Saves `text` as the bot's newest seat notes version.
    pub async fn save_bot_memory(
        &self,
        bot_id: &str,
        text: &str,
        source: &str,
    ) -> Result<SeatNoteVersion> {
        Self::validate_name(bot_id)?;
        let created_at = Utc::now().to_rfc3339();
        let version: i64 = sqlx::query_scalar(
            "INSERT INTO bot_seat_notes (bot_id, version, text, source, created_at) \
             SELECT ?1, COALESCE(MAX(version), 0) + 1, ?2, ?3, ?4 FROM bot_seat_notes \
             WHERE bot_id = ?1 RETURNING version",
        )
        .bind(bot_id)
        .bind(text)
        .bind(source)
        .bind(&created_at)
        .fetch_one(self.pool.as_ref())
        .await?;
        Ok(SeatNoteVersion {
            version,
            text: text.to_owned(),
            source: source.to_owned(),
            created_at,
        })
    }

    /// Saves the version before the newest again as the newest; undoing the first save leaves the
    /// notes empty. Refused when there is nothing to undo.
    pub async fn undo_bot_memory(&self, bot_id: &str) -> Result<SeatNoteVersion> {
        let versions = self.seat_notes(bot_id).await?;
        let previous = match versions.as_slice() {
            [_, previous, ..] => previous.text.clone(),
            [_] => String::new(),
            [] => {
                return Err(AppError::Validation(format!(
                    "{bot_id} has no seat notes to undo"
                )))
            }
        };
        self.save_bot_memory(bot_id, &previous, "undo").await
    }
}

#[cfg(test)]
#[path = "agent_task_memory_tests.rs"]
mod tests;
