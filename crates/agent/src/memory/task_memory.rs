//! Versioned seat notes retained for legacy imports and operator edits.
use std::sync::Arc;

use chrono::Utc;

use rushdino_common::{AppError, Result};
use serde::Serialize;
use sqlx::{Row, SqlitePool};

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

    /// Every version of the bot's seat notes, newest first.
    pub async fn seat_notes(&self, bot_id: &str) -> Result<Vec<SeatNoteVersion>> {
        Self::validate_name(bot_id)?;
        let rows = sqlx::query(
            "SELECT version, text, source, created_at FROM bot_notes WHERE bot_id = ?1 \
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

    /// The current complete note and its provenance, without loading old revisions.
    pub async fn current_seat_note(&self, bot_id: &str) -> Result<Option<SeatNoteVersion>> {
        Self::validate_name(bot_id)?;
        let row = sqlx::query(
            "SELECT version, text, source, created_at FROM bot_notes WHERE bot_id = ?1 \
             ORDER BY version DESC LIMIT 1",
        )
        .bind(bot_id)
        .fetch_optional(self.pool.as_ref())
        .await?;
        Ok(row.map(|row| SeatNoteVersion {
            version: row.get("version"),
            text: row.get("text"),
            source: row.get("source"),
            created_at: row.get("created_at"),
        }))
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
            "INSERT INTO bot_notes (bot_id, version, text, source, created_at) \
             SELECT ?1, COALESCE(MAX(version), 0) + 1, ?2, ?3, ?4 FROM bot_notes \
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
#[path = "task_memory_tests.rs"]
mod tests;
