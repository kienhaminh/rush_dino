use chrono::Utc;
use sqlx::{Row, SqliteConnection};

use crate::conversation_mapper::{map_message, role_to_str};
use rushdino_common::{models::Message, AppError, Result};

use super::ConversationManager;

impl ConversationManager {
    pub async fn save_message(&self, conversation_id: &str, message: &Message) -> Result<()> {
        self.save_message_inner(conversation_id, message, false)
            .await?;
        Ok(())
    }

    /// Inserts `message` only when `(message.id, conversation_id)` does not already exist.
    /// Returns `true` when inserted, `false` when skipped (safe across retries).
    pub(crate) async fn save_message_idempotent(
        &self,
        conversation_id: &str,
        message: &Message,
    ) -> Result<bool> {
        self.save_message_inner(conversation_id, message, true)
            .await
    }

    async fn save_message_inner(
        &self,
        conversation_id: &str,
        message: &Message,
        skip_existing: bool,
    ) -> Result<bool> {
        // FTS preparation may read shadow tables before the first message write.
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let inserted = self
            .insert_message(&mut tx, conversation_id, message, skip_existing)
            .await?;
        if inserted {
            sqlx::query("UPDATE conversations SET updated_at = ?1 WHERE id = ?2")
                .bind(Utc::now().to_rfc3339())
                .bind(conversation_id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        if inserted {
            self.notify_commit(conversation_id);
        }
        Ok(inserted)
    }

    pub async fn insert_message(
        &self,
        connection: &mut SqliteConnection,
        conversation_id: &str,
        message: &Message,
        skip_existing: bool,
    ) -> Result<bool> {
        let tool_calls = message
            .tool_calls
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| AppError::Validation(format!("invalid tool_calls JSON: {e}")))?;
        let (rich_content, rich_content_encoding) =
            crate::conversation_storage::encode_rich_content(
                &message.content,
                message.rich_content.as_ref(),
            )?;

        let sql = if skip_existing {
            "INSERT INTO messages (id, conversation_id, role, content, tool_calls, rich_content, thinking, created_at, rich_content_encoding, anthropic_content) SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10 WHERE NOT EXISTS (SELECT 1 FROM messages WHERE id=?1 AND conversation_id=?2)"
        } else {
            "INSERT INTO messages (id, conversation_id, role, content, tool_calls, rich_content, thinking, created_at, rich_content_encoding, anthropic_content) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)"
        };
        let result = sqlx::query(sql)
            .bind(&message.id)
            .bind(conversation_id)
            .bind(role_to_str(&message.role))
            .bind(&message.content)
            .bind(tool_calls)
            .bind(rich_content)
            .bind(&message.thinking)
            .bind(message.created_at.to_rfc3339())
            .bind(rich_content_encoding)
            .bind(
                message
                    .anthropic_content
                    .as_ref()
                    .map(serde_json::to_string)
                    .transpose()
                    .map_err(|e| AppError::Validation(format!("invalid Anthropic content: {e}")))?,
            )
            .execute(connection)
            .await?;
        Ok(result.rows_affected() != 0)
    }

    /// Messages from `start` onward, or `None` when `start` is not in the conversation.
    pub(super) async fn messages_from(
        &self,
        conversation_id: &str,
        start: &str,
    ) -> Result<Option<Vec<Message>>> {
        let rows = sqlx::query(
            "SELECT id, role, content, tool_calls, rich_content, rich_content_encoding, thinking, anthropic_content, created_at \
             FROM messages WHERE conversation_id = ?1 AND created_at >= \
             (SELECT created_at FROM messages WHERE id = ?2 AND conversation_id = ?1) \
             ORDER BY created_at ASC",
        )
        .bind(conversation_id)
        .bind(start)
        .fetch_all(self.pool.as_ref())
        .await?;
        let mut messages = rows
            .into_iter()
            .map(map_message)
            .collect::<Result<Vec<_>>>()?;
        Ok(messages
            .iter()
            .position(|message| message.id == start)
            .map(|at| messages.split_off(at)))
    }

    pub async fn get_messages(&self, conversation_id: &str) -> Result<Vec<Message>> {
        let mut connection =
            rushdino_common::timing::measure("history_read", "acquire", self.pool.acquire())
                .await?;
        let execute = rushdino_common::timing::Stage::new("history_read", "execute");
        let rows = sqlx::query(
            "SELECT id, role, content, tool_calls, rich_content, rich_content_encoding, thinking, anthropic_content, created_at FROM messages WHERE conversation_id = ?1 ORDER BY created_at ASC",
        )
        .bind(conversation_id)
        .fetch_all(&mut *connection)
        .await?;
        execute.finish();
        drop(connection);
        rows.into_iter().map(map_message).collect()
    }

    /// The operator's transcript keeps sent messages stable across run completion.
    /// Model context continues to use `get_messages`, without interleaved notifications.
    pub async fn display_messages(&self, conversation_id: &str) -> Result<Vec<Message>> {
        let rows = sqlx::query(
            "SELECT m.id,m.role,m.content,m.tool_calls,m.rich_content,m.rich_content_encoding,\
             m.thinking,m.created_at,NULL AS run_trace_id,0 AS stream,m.rowid AS position \
             FROM messages m WHERE m.conversation_id=?1 \
             AND m.id NOT IN(SELECT n.final_message_id FROM user_notifications n \
                 WHERE n.conversation_id=?1 AND n.kind='progress' AND n.final_message_id IS NOT NULL) \
             UNION ALL \
             SELECT 'notification:'||n.id,'assistant',n.text,NULL,n.rich_content,\
             CASE WHEN n.rich_content IS NULL THEN 'markdown' ELSE 'json' END,NULL,\
             n.created_at,r.trace_id,1,n.rowid FROM user_notifications n \
             LEFT JOIN runtime_runs r ON r.id=n.run_id AND r.conversation_id=n.conversation_id \
             WHERE n.conversation_id=?1 AND n.kind='progress' \
             ORDER BY created_at,stream,position",
        )
        .bind(conversation_id)
        .fetch_all(self.pool.as_ref())
        .await?;
        rows.into_iter()
            .map(|row| {
                let trace_id = row.try_get("run_trace_id")?;
                let mut message = map_message(row)?;
                message.trace_id = trace_id;
                Ok(message)
            })
            .collect()
    }
}
