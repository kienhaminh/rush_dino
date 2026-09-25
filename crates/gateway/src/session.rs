use serde::Serialize;
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use rushdino_common::{models::LOCAL_CONVERSATION_OWNER_ID, AppError, Result};

/// Tracks delivery state per owner, channel, external chat, and thread.
pub struct SessionManager {
    pool: SqlitePool,
}

#[derive(Debug, Clone, Serialize)]
pub struct GatewaySessionRecord {
    pub id: String,
    pub owner_id: String,
    pub channel_id: String,
    pub sender_id: String,
    pub external_thread_id: String,
    pub conversation_id: String,
    pub last_active: String,
    pub last_run_id: Option<String>,
    pub last_delivery_at: Option<String>,
    pub last_error: Option<String>,
}

impl SessionManager {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Return the existing gateway session for this sender, or atomically create a new session.
    ///
    /// Uses INSERT OR IGNORE to avoid a TOCTOU race when two messages from the same
    /// (channel_id, sender_id) pair arrive concurrently.
    pub async fn get_or_create(
        &self,
        channel_id: &str,
        sender_id: &str,
    ) -> Result<GatewaySessionRecord> {
        self.get_or_create_for_identity(LOCAL_CONVERSATION_OWNER_ID, channel_id, sender_id, None)
            .await
    }

    pub async fn get_or_create_for_identity(
        &self,
        owner_id: &str,
        channel_id: &str,
        external_chat_id: &str,
        external_thread_id: Option<&str>,
    ) -> Result<GatewaySessionRecord> {
        if owner_id.trim().is_empty()
            || channel_id.trim().is_empty()
            || external_chat_id.trim().is_empty()
        {
            return Err(AppError::Validation(
                "gateway owner, channel, and external chat ID are required".to_owned(),
            ));
        }
        let thread_id = external_thread_id.unwrap_or_default();
        let now = chrono::Utc::now().to_rfc3339();
        let mut tx = self.pool.begin().await?;

        // Create the conversation identity first. Its unique index resolves
        // concurrent deliveries for the same channel/chat/thread tuple.
        let conversation_id = Uuid::new_v4().to_string();
        let title = format!("{channel_id} conversation");
        sqlx::query(
            "INSERT OR IGNORE INTO conversations \
             (id, title, kind, archived_at, created_at, updated_at, owner_id, source, \
              external_chat_id, external_thread_id) \
             VALUES (?1, ?2, 'user', NULL, ?3, ?3, ?4, ?5, ?6, ?7)",
        )
        .bind(&conversation_id)
        .bind(title)
        .bind(&now)
        .bind(owner_id)
        .bind(channel_id)
        .bind(external_chat_id)
        .bind(thread_id)
        .execute(&mut *tx)
        .await?;
        let conversation_id: String = sqlx::query_scalar(
            "SELECT id FROM conversations \
             WHERE owner_id = ?1 AND source = ?2 AND external_chat_id = ?3 \
               AND external_thread_id = ?4 AND kind = 'user'",
        )
        .bind(owner_id)
        .bind(channel_id)
        .bind(external_chat_id)
        .bind(thread_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| {
            AppError::Agent("gateway conversation could not be resolved after insert".to_owned())
        })?;

        let session_id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT OR IGNORE INTO gateway_sessions \
             (id, owner_id, channel_id, sender_id, external_thread_id, conversation_id, last_active) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )
        .bind(&session_id)
        .bind(owner_id)
        .bind(channel_id)
        .bind(external_chat_id)
        .bind(thread_id)
        .bind(&conversation_id)
        .bind(&now)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE gateway_sessions SET last_active = ?1 \
             WHERE owner_id = ?2 AND channel_id = ?3 AND sender_id = ?4 \
               AND external_thread_id = ?5",
        )
        .bind(&now)
        .bind(owner_id)
        .bind(channel_id)
        .bind(external_chat_id)
        .bind(thread_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;

        self.get_by_identity(owner_id, channel_id, external_chat_id, thread_id)
            .await
    }

    pub async fn list_sessions(&self, limit: i64) -> Result<Vec<GatewaySessionRecord>> {
        let rows = sqlx::query(
            "SELECT id, owner_id, channel_id, sender_id, external_thread_id, conversation_id, last_active, \
                last_run_id, last_delivery_at, last_error \
             FROM gateway_sessions \
             ORDER BY last_active DESC \
             LIMIT ?1",
        )
        .bind(limit.max(1))
        .fetch_all(&self.pool)
        .await?;

        Ok(rows.into_iter().map(map_session_row).collect())
    }

    pub async fn note_run_started(&self, session_id: &str, run_id: &str) -> Result<()> {
        sqlx::query(
            "UPDATE gateway_sessions \
             SET last_run_id = ?2, last_error = NULL \
             WHERE id = ?1",
        )
        .bind(session_id)
        .bind(run_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn note_delivery_result(
        &self,
        session_id: &str,
        run_id: &str,
        error: Option<&str>,
    ) -> Result<()> {
        let delivered_at = if error.is_none() {
            Some(chrono::Utc::now().to_rfc3339())
        } else {
            None
        };
        sqlx::query(
            "UPDATE gateway_sessions \
             SET last_run_id = ?2, last_delivery_at = COALESCE(?3, last_delivery_at), last_error = ?4 \
             WHERE id = ?1",
        )
        .bind(session_id)
        .bind(run_id)
        .bind(delivered_at)
        .bind(error)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn reset_session(&self, session_id: &str) -> Result<()> {
        sqlx::query("DELETE FROM gateway_sessions WHERE id = ?1")
            .bind(session_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn get_by_id(&self, session_id: &str) -> Result<Option<GatewaySessionRecord>> {
        let row = sqlx::query(
            "SELECT id, owner_id, channel_id, sender_id, external_thread_id, conversation_id, last_active, \
                last_run_id, last_delivery_at, last_error \
             FROM gateway_sessions \
             WHERE id = ?1",
        )
        .bind(session_id)
        .fetch_optional(&self.pool)
        .await?;

        Ok(row.map(map_session_row))
    }

    async fn get_by_identity(
        &self,
        owner_id: &str,
        channel_id: &str,
        sender_id: &str,
        external_thread_id: &str,
    ) -> Result<GatewaySessionRecord> {
        let row = sqlx::query(
            "SELECT id, owner_id, channel_id, sender_id, external_thread_id, conversation_id, last_active, \
                last_run_id, last_delivery_at, last_error \
             FROM gateway_sessions \
             WHERE owner_id = ?1 AND channel_id = ?2 AND sender_id = ?3 \
               AND external_thread_id = ?4",
        )
        .bind(owner_id)
        .bind(channel_id)
        .bind(sender_id)
        .bind(external_thread_id)
        .fetch_one(&self.pool)
        .await?;

        Ok(map_session_row(row))
    }
}

fn map_session_row(row: sqlx::sqlite::SqliteRow) -> GatewaySessionRecord {
    GatewaySessionRecord {
        id: row.get("id"),
        owner_id: row.get("owner_id"),
        channel_id: row.get("channel_id"),
        sender_id: row.get("sender_id"),
        external_thread_id: row.get("external_thread_id"),
        conversation_id: row.get("conversation_id"),
        last_active: row.get("last_active"),
        last_run_id: row.get("last_run_id"),
        last_delivery_at: row.get("last_delivery_at"),
        last_error: row.get("last_error"),
    }
}

#[cfg(test)]
mod tests {
    use sqlx::sqlite::SqlitePoolOptions;

    use rushdino_common::db::run_migrations;

    use super::*;

    async fn create_manager() -> SessionManager {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("connect sqlite");
        run_migrations(&pool).await.expect("run migrations");
        SessionManager::new(pool)
    }

    #[tokio::test]
    async fn get_or_create_reuses_existing_session_and_refreshes_last_active() {
        let manager = create_manager().await;
        let first = manager
            .get_or_create("telegram", "chat-1")
            .await
            .expect("first session");
        tokio::time::sleep(tokio::time::Duration::from_millis(5)).await;
        let second = manager
            .get_or_create("telegram", "chat-1")
            .await
            .expect("second session");

        assert_eq!(first.id, second.id);
        assert_eq!(first.conversation_id, second.conversation_id);
        assert!(second.last_active >= first.last_active);
    }

    #[tokio::test]
    async fn resetting_transport_session_keeps_conversation_identity_stable() {
        let manager = create_manager().await;
        let first = manager
            .get_or_create("slack", "channel-1")
            .await
            .expect("first session");
        manager
            .reset_session(&first.id)
            .await
            .expect("reset session");

        let second = manager
            .get_or_create("slack", "channel-1")
            .await
            .expect("new session");

        assert_ne!(first.id, second.id);
        // The transport session changes, while the channel/chat identity remains stable.
        assert_eq!(first.conversation_id, second.conversation_id);
    }

    #[tokio::test]
    async fn session_identity_separates_owner_channel_chat_and_thread() {
        let manager = create_manager().await;
        let root = manager
            .get_or_create_for_identity("local", "telegram", "chat-1", None)
            .await
            .expect("root conversation");
        let reconnect = manager
            .get_or_create_for_identity("local", "telegram", "chat-1", None)
            .await
            .expect("reconnect conversation");
        let thread = manager
            .get_or_create_for_identity("local", "telegram", "chat-1", Some("topic-1"))
            .await
            .expect("thread conversation");
        let other_channel = manager
            .get_or_create_for_identity("local", "discord", "chat-1", None)
            .await
            .expect("other channel conversation");
        let other_owner = manager
            .get_or_create_for_identity("other", "telegram", "chat-1", None)
            .await
            .expect("other owner conversation");

        assert_eq!(root.conversation_id, reconnect.conversation_id);
        assert_ne!(root.conversation_id, thread.conversation_id);
        assert_ne!(root.conversation_id, other_channel.conversation_id);
        assert_ne!(root.conversation_id, other_owner.conversation_id);
        assert_eq!(thread.external_thread_id, "topic-1");
    }
}
