//! SQLite session store backed by `sessions` and `messages` tables, preserving full original
//! history across compactions.
use chrono::{DateTime, Utc};
use rushdino_common::{
    AppError, Result, db,
    models::{Message, Role, ToolCall},
};
use serde_json::Value;
use sqlx::{Row, SqlitePool};

use super::snapshot::ContextSnapshot;

/// Persisted compaction checkpoint covering messages up to and including `upto_message_id`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactionState {
    pub summary: String,
    pub upto_message_id: String,
}

/// Active context loaded for a session: optional compaction summary, frozen prefix snapshot,
/// and active messages after compaction.
#[derive(Debug, Clone, Default)]
pub struct LoadedSession {
    pub compaction: Option<CompactionState>,
    pub context_snapshot: Option<ContextSnapshot>,
    pub messages: Vec<Message>,
}

/// Lightweight session metadata returned for session lists across devices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionMeta {
    pub id: String,
    pub bot_id: String,
    pub status: String,
    pub title: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Persisted message paired with its monotonically increasing `seq` cursor for pagination/sync.
#[derive(Debug, Clone)]
pub struct StoredMessage {
    pub seq: i64,
    pub message: Message,
}

/// Concrete SQLite-backed session store using `sessions` and `messages` tables.
#[derive(Clone)]
pub struct SessionStore {
    pool: SqlitePool,
}

impl SessionStore {
    /// Connects to a SQLite URL (e.g. `sqlite://path/to/sessions.db?mode=rwc` or `sqlite::memory:`)
    /// and applies baseline migrations.
    pub async fn connect(database_url: &str) -> Result<Self> {
        let pool = db::open_pool(database_url).await?;
        Self::from_pool(pool).await
    }

    /// Wraps an existing [`SqlitePool`] and ensures baseline migrations are applied.
    pub async fn from_pool(pool: SqlitePool) -> Result<Self> {
        db::run_migrations(&pool).await?;
        Ok(Self { pool })
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    /// Lists all sessions ordered by most recently updated first.
    pub async fn list_sessions(&self) -> Result<Vec<SessionMeta>> {
        let rows = sqlx::query(
            "SELECT id, bot_id, status, title, created_at, updated_at FROM sessions ORDER BY updated_at DESC, id ASC",
        )
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(row_to_session_meta).collect()
    }

    /// Updates a session's lifecycle status (`idle`, `running`, `completed`).
    pub async fn set_status(&self, session_id: &str, status: &str) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        sqlx::query("UPDATE sessions SET status = ?1, updated_at = ?2 WHERE id = ?3")
            .bind(status)
            .bind(&now)
            .bind(session_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Resets any stale `running` sessions back to `idle` after an unclean server restart.
    pub async fn reset_stale_running(&self) -> Result<usize> {
        let now = Utc::now().to_rfc3339();
        let res = sqlx::query(
            "UPDATE sessions SET status = 'idle', updated_at = ?1 WHERE status = 'running'",
        )
        .bind(&now)
        .execute(&self.pool)
        .await?;
        Ok(usize::try_from(res.rows_affected()).unwrap_or(0))
    }

    /// Ensures a bot's primary continuous session row exists with its `bot_id` and title.
    pub async fn ensure_bot_session(
        &self,
        session_id: &str,
        bot_id: &str,
        title: &str,
    ) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT INTO sessions (id, bot_id, title, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?4)
             ON CONFLICT(id) DO UPDATE SET bot_id = excluded.bot_id",
        )
        .bind(session_id)
        .bind(bot_id)
        .bind(title)
        .bind(&now)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Returns the latest persisted message `seq` in `session_id`, if any.
    pub async fn latest_seq(&self, session_id: &str) -> Result<Option<i64>> {
        let seq: Option<i64> =
            sqlx::query_scalar("SELECT MAX(seq) FROM messages WHERE session_id = ?1")
                .bind(session_id)
                .fetch_one(&self.pool)
                .await?;
        Ok(seq)
    }

    /// Loads messages within `[center_seq - before ..= center_seq + after]` in chronological order.
    pub async fn load_messages_around(
        &self,
        session_id: &str,
        center_seq: i64,
        before: i64,
        after: i64,
    ) -> Result<Vec<StoredMessage>> {
        let min_seq = center_seq.saturating_sub(before.max(0));
        let max_seq = center_seq.saturating_add(after.max(0));
        let rows = sqlx::query(
            "SELECT seq, id, role, content, tool_calls, thinking, anthropic_content, created_at
             FROM messages
             WHERE session_id = ?1 AND seq >= ?2 AND seq <= ?3
             ORDER BY seq ASC",
        )
        .bind(session_id)
        .bind(min_seq)
        .bind(max_seq)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(row_to_stored_message).collect()
    }

    /// Updates a session's display title, creating the session row if it does not exist yet.
    pub async fn set_title(&self, session_id: &str, title: &str) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT INTO sessions (id, title, created_at, updated_at) VALUES (?1, ?2, ?3, ?3)
             ON CONFLICT(id) DO UPDATE SET title = excluded.title, updated_at = excluded.updated_at",
        )
        .bind(session_id)
        .bind(title)
        .bind(&now)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Reads the uncompacted transcript in chronological order, supporting backward pagination
    /// (`before_seq`) so remote clients can scroll up through full history.
    pub async fn load_full_history(
        &self,
        session_id: &str,
        before_seq: Option<i64>,
        limit: i64,
    ) -> Result<Vec<StoredMessage>> {
        let limit = limit.clamp(1, 500);
        let rows = match before_seq {
            Some(cursor) => sqlx::query(
                "SELECT seq, id, role, content, tool_calls, thinking, anthropic_content, created_at
                     FROM messages
                     WHERE session_id = ?1 AND seq < ?2
                     ORDER BY seq DESC
                     LIMIT ?3",
            )
            .bind(session_id)
            .bind(cursor)
            .bind(limit)
            .fetch_all(&self.pool)
            .await?,
            None => sqlx::query(
                "SELECT seq, id, role, content, tool_calls, thinking, anthropic_content, created_at
                     FROM messages
                     WHERE session_id = ?1
                     ORDER BY seq DESC
                     LIMIT ?2",
            )
            .bind(session_id)
            .bind(limit)
            .fetch_all(&self.pool)
            .await?,
        };

        let mut items: Vec<StoredMessage> = rows
            .into_iter()
            .map(row_to_stored_message)
            .collect::<Result<_>>()?;
        items.reverse();
        Ok(items)
    }

    /// Lists finished/idle sessions updated after `since`, excluding currently running sessions.
    pub async fn list_sessions_updated_since(
        &self,
        since: Option<DateTime<Utc>>,
        limit: i64,
    ) -> Result<Vec<SessionMeta>> {
        let limit = limit.clamp(1, 200);
        let rows = match since {
            Some(ts) => {
                sqlx::query(
                    "SELECT id, bot_id, status, title, created_at, updated_at
                     FROM sessions
                     WHERE status != 'running' AND updated_at > ?1
                     ORDER BY updated_at DESC, id ASC
                     LIMIT ?2",
                )
                .bind(ts.to_rfc3339())
                .bind(limit)
                .fetch_all(&self.pool)
                .await?
            }
            None => {
                sqlx::query(
                    "SELECT id, bot_id, status, title, created_at, updated_at
                     FROM sessions
                     WHERE status != 'running'
                     ORDER BY updated_at DESC, id ASC
                     LIMIT ?1",
                )
                .bind(limit)
                .fetch_all(&self.pool)
                .await?
            }
        };

        rows.into_iter().map(row_to_session_meta).collect()
    }

    /// Loads chronological messages from `session_id`, optionally bounded by `since` and/or `after_seq`.
    pub async fn load_messages_window(
        &self,
        session_id: &str,
        since: Option<DateTime<Utc>>,
        after_seq: Option<i64>,
        limit: i64,
    ) -> Result<Vec<StoredMessage>> {
        let limit = limit.clamp(1, 200);
        let min_seq = after_seq.unwrap_or(0);
        let rows = match since {
            Some(ts) => sqlx::query(
                "SELECT seq, id, role, content, tool_calls, thinking, anthropic_content, created_at
                     FROM messages
                     WHERE session_id = ?1 AND seq > ?2 AND created_at > ?3
                     ORDER BY seq ASC
                     LIMIT ?4",
            )
            .bind(session_id)
            .bind(min_seq)
            .bind(ts.to_rfc3339())
            .bind(limit)
            .fetch_all(&self.pool)
            .await?,
            None => sqlx::query(
                "SELECT seq, id, role, content, tool_calls, thinking, anthropic_content, created_at
                     FROM messages
                     WHERE session_id = ?1 AND seq > ?2
                     ORDER BY seq ASC
                     LIMIT ?3",
            )
            .bind(session_id)
            .bind(min_seq)
            .bind(limit)
            .fetch_all(&self.pool)
            .await?,
        };
        rows.into_iter().map(row_to_stored_message).collect()
    }

    /// Searches user/assistant messages across sessions by case-insensitive substring match.
    pub async fn search_messages(
        &self,
        query: &str,
        since: Option<DateTime<Utc>>,
        limit: i64,
    ) -> Result<Vec<(String, StoredMessage)>> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        let pattern = format!("%{}%", trimmed.to_lowercase());
        let limit = limit.clamp(1, 100);
        let rows = match since {
            Some(ts) => {
                sqlx::query(
                    "SELECT session_id, seq, id, role, content, tool_calls, thinking, anthropic_content, created_at
                     FROM messages
                     WHERE role IN ('user', 'assistant')
                       AND created_at > ?1
                       AND lower(content) LIKE ?2
                     ORDER BY seq DESC
                     LIMIT ?3",
                )
                .bind(ts.to_rfc3339())
                .bind(&pattern)
                .bind(limit)
                .fetch_all(&self.pool)
                .await?
            }
            None => {
                sqlx::query(
                    "SELECT session_id, seq, id, role, content, tool_calls, thinking, anthropic_content, created_at
                     FROM messages
                     WHERE role IN ('user', 'assistant')
                       AND lower(content) LIKE ?1
                     ORDER BY seq DESC
                     LIMIT ?2",
                )
                .bind(&pattern)
                .bind(limit)
                .fetch_all(&self.pool)
                .await?
            }
        };

        let mut results = Vec::with_capacity(rows.len());
        for row in rows {
            let session_id: String = row.try_get("session_id")?;
            let stored = row_to_stored_message(row)?;
            results.push((session_id, stored));
        }
        results.reverse();
        Ok(results)
    }
    /// Loads the active compaction checkpoint, frozen prefix snapshot, and post-compaction messages.
    pub async fn load(&self, session_id: &str) -> Result<LoadedSession> {
        let session_row = sqlx::query(
            "SELECT compaction_summary, compacted_upto_seq, compacted_upto_message_id, context_snapshot
             FROM sessions
             WHERE id = ?1",
        )
        .bind(session_id)
        .fetch_optional(&self.pool)
        .await?;

        let Some(row) = session_row else {
            return Ok(LoadedSession::default());
        };

        let summary: Option<String> = row.try_get("compaction_summary")?;
        let upto_seq: Option<i64> = row.try_get("compacted_upto_seq")?;
        let upto_id: Option<String> = row.try_get("compacted_upto_message_id")?;
        let snapshot_raw: Option<String> = row.try_get("context_snapshot")?;
        let compaction = match (summary, upto_id) {
            (Some(summary), Some(upto_message_id)) => Some(CompactionState {
                summary,
                upto_message_id,
            }),
            _ => None,
        };
        let context_snapshot = snapshot_raw
            .as_deref()
            .and_then(|raw| serde_json::from_str::<ContextSnapshot>(raw).ok());

        let after_seq = upto_seq.unwrap_or(0);
        let msg_rows = sqlx::query(
            "SELECT seq, id, role, content, tool_calls, thinking, anthropic_content, created_at
             FROM messages
             WHERE session_id = ?1 AND seq > ?2
             ORDER BY seq ASC",
        )
        .bind(session_id)
        .bind(after_seq)
        .fetch_all(&self.pool)
        .await?;

        let messages = msg_rows
            .into_iter()
            .map(|r| row_to_stored_message(r).map(|s| s.message))
            .collect::<Result<Vec<_>>>()?;

        Ok(LoadedSession {
            compaction,
            context_snapshot,
            messages,
        })
    }

    /// Persists the frozen prefix snapshot and chronological runtime deltas for `session_id`.
    pub async fn set_context_snapshot(
        &self,
        session_id: &str,
        snapshot: &ContextSnapshot,
    ) -> Result<()> {
        let encoded = serde_json::to_string(snapshot).map_err(|e| {
            AppError::Validation(format!("failed to serialize context snapshot: {e}"))
        })?;
        let now = Utc::now().to_rfc3339();
        sqlx::query("UPDATE sessions SET context_snapshot = ?1, updated_at = ?2 WHERE id = ?3")
            .bind(&encoded)
            .bind(&now)
            .bind(session_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Appends messages to `session_id` attributed to the default primary bot.
    pub async fn append(&self, session_id: &str, messages: &[Message]) -> Result<()> {
        self.append_for_bot(
            session_id,
            rushdino_common::constants::MAIN_BOT_ID,
            messages,
        )
        .await
    }

    /// Appends messages to `session_id`, stamping `bot_id` on both the session (if created) and
    /// every persisted message row.
    pub async fn append_for_bot(
        &self,
        session_id: &str,
        bot_id: &str,
        messages: &[Message],
    ) -> Result<()> {
        if messages.is_empty() {
            return Ok(());
        }
        let now = Utc::now().to_rfc3339();
        let mut tx = self.pool.begin().await?;

        sqlx::query(
            "INSERT INTO sessions (id, bot_id, title, created_at, updated_at) VALUES (?1, ?2, '', ?3, ?3)
             ON CONFLICT(id) DO UPDATE SET updated_at = excluded.updated_at",
        )
        .bind(session_id)
        .bind(bot_id)
        .bind(&now)
        .execute(&mut *tx)
        .await?;

        for msg in messages {
            let role = role_to_str(&msg.role);
            let tool_calls = encode_optional_json(msg.tool_calls.as_ref())?;
            let anthropic_content = encode_optional_json(msg.anthropic_content.as_ref())?;

            sqlx::query(
                "INSERT INTO messages
                 (id, session_id, bot_id, role, content, tool_calls, thinking, anthropic_content, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            )
            .bind(&msg.id)
            .bind(session_id)
            .bind(bot_id)
            .bind(role)
            .bind(&msg.content)
            .bind(tool_calls)
            .bind(&msg.thinking)
            .bind(anthropic_content)
            .bind(msg.created_at.to_rfc3339())
            .execute(&mut *tx)
            .await?;
        }

        tx.commit().await?;
        Ok(())
    }

    /// Persists a compaction checkpoint pointing at `compaction.upto_message_id`.
    pub async fn set_compaction(
        &self,
        session_id: &str,
        compaction: &CompactionState,
    ) -> Result<()> {
        let seq_row = sqlx::query(
            "SELECT seq FROM messages WHERE session_id = ?1 AND id = ?2 ORDER BY seq DESC LIMIT 1",
        )
        .bind(session_id)
        .bind(&compaction.upto_message_id)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = seq_row else {
            return Err(AppError::NotFound(format!(
                "message '{}' not found in session '{session_id}'",
                compaction.upto_message_id
            )));
        };
        let seq: i64 = row.try_get("seq")?;
        let now = Utc::now().to_rfc3339();

        sqlx::query(
            "UPDATE sessions
             SET compaction_summary = ?1,
                 compacted_upto_seq = ?2,
                 compacted_upto_message_id = ?3,
                 context_snapshot = NULL,
                 updated_at = ?4
             WHERE id = ?5",
        )
        .bind(&compaction.summary)
        .bind(seq)
        .bind(&compaction.upto_message_id)
        .bind(&now)
        .bind(session_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Deletes `session_id` and all of its messages.
    pub async fn clear(&self, session_id: &str) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM messages WHERE session_id = ?1")
            .bind(session_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM sessions WHERE id = ?1")
            .bind(session_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }
}

fn row_to_session_meta(row: sqlx::sqlite::SqliteRow) -> Result<SessionMeta> {
    Ok(SessionMeta {
        id: row.try_get("id")?,
        bot_id: row.try_get("bot_id")?,
        status: row.try_get("status")?,
        title: row.try_get("title")?,
        created_at: parse_timestamp(&row.try_get::<String, _>("created_at")?)?,
        updated_at: parse_timestamp(&row.try_get::<String, _>("updated_at")?)?,
    })
}

fn row_to_stored_message(row: sqlx::sqlite::SqliteRow) -> Result<StoredMessage> {
    let seq: i64 = row.try_get("seq")?;
    let id: String = row.try_get("id")?;
    let role_raw: String = row.try_get("role")?;
    let content: String = row.try_get("content")?;
    let tool_calls_raw: Option<String> = row.try_get("tool_calls")?;
    let thinking: Option<String> = row.try_get("thinking")?;
    let anthropic_raw: Option<String> = row.try_get("anthropic_content")?;
    let created_raw: String = row.try_get("created_at")?;

    let role = parse_role(&role_raw)?;
    let tool_calls: Option<Vec<ToolCall>> = decode_optional_json(tool_calls_raw.as_deref())?;
    let anthropic_content: Option<Vec<Value>> = decode_optional_json(anthropic_raw.as_deref())?;
    let created_at = parse_timestamp(&created_raw)?;

    let message = Message {
        tool_calls,
        thinking,
        anthropic_content,
        created_at,
        ..Message::new(id, role, content)
    };
    Ok(StoredMessage { seq, message })
}

fn encode_optional_json<T: serde::Serialize>(value: Option<&T>) -> Result<Option<String>> {
    value
        .map(serde_json::to_string)
        .transpose()
        .map_err(|e| AppError::Validation(format!("json encode failed: {e}")))
}

fn decode_optional_json<T: serde::de::DeserializeOwned>(raw: Option<&str>) -> Result<Option<T>> {
    raw.map(serde_json::from_str)
        .transpose()
        .map_err(|e| AppError::Validation(format!("json decode failed: {e}")))
}

fn role_to_str(role: &Role) -> &'static str {
    match role {
        Role::System => "system",
        Role::User => "user",
        Role::Assistant => "assistant",
        Role::Tool => "tool",
    }
}

fn parse_role(raw: &str) -> Result<Role> {
    match raw {
        "system" => Ok(Role::System),
        "user" => Ok(Role::User),
        "assistant" => Ok(Role::Assistant),
        "tool" => Ok(Role::Tool),
        other => Err(AppError::Validation(format!(
            "unknown message role '{other}'"
        ))),
    }
}

fn parse_timestamp(raw: &str) -> Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|e| AppError::Validation(format!("invalid timestamp '{raw}': {e}")))
}
