use std::sync::Arc;

use chrono::Utc;
use sqlx::{Row, SqliteConnection, SqlitePool};
use uuid::Uuid;

use crate::conversation_mapper::{map_conversation, map_message, role_to_str};
use rushdino_common::{
    models::{Conversation, ConversationKind, Message},
    AppError, Result,
};

/// User turns a newly selected model receives from the prior conversation.
pub const SWITCH_CONTEXT_EXCHANGES: usize = 8;

#[derive(Debug, Clone)]
pub struct ConversationRecord {
    pub conversation: Conversation,
    pub archived_at: Option<chrono::DateTime<Utc>>,
}

struct ConversationIdentity<'a> {
    owner_id: &'a str,
    source: &'a str,
    kind: ConversationKind,
    background_kind: Option<&'a str>,
}

pub struct ConversationManager {
    pool: Arc<SqlitePool>,
}

impl ConversationManager {
    pub(crate) fn pool(&self) -> Arc<SqlitePool> {
        self.pool.clone()
    }
    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self { pool }
    }

    /// Create an internal agent conversation. User-facing conversations must
    /// use one of the explicit user conversation APIs.
    pub async fn create_conversation_with_id(&self, id: &str, title: &str) -> Result<Conversation> {
        self.create_agent_conversation_with_id(id, title).await
    }

    pub async fn create_agent_conversation_with_id(
        &self,
        id: &str,
        title: &str,
    ) -> Result<Conversation> {
        self.create_conversation_record(
            id,
            title,
            ConversationIdentity {
                owner_id: "local",
                source: "agent",
                kind: ConversationKind::Agent,
                background_kind: None,
            },
        )
        .await
    }

    pub async fn create_user_conversation_with_id(
        &self,
        id: &str,
        title: &str,
        owner_id: &str,
        source: &str,
    ) -> Result<Conversation> {
        self.create_conversation_record(
            id,
            title,
            ConversationIdentity {
                owner_id,
                source,
                kind: ConversationKind::User,
                background_kind: None,
            },
        )
        .await
    }

    /// The conversation of a general UI action, which keeps its kind of action.
    pub async fn create_background_conversation(
        &self,
        title: &str,
        background_kind: &str,
    ) -> Result<Conversation> {
        self.create_conversation_record(
            &Uuid::new_v4().to_string(),
            title,
            ConversationIdentity {
                owner_id: rushdino_common::models::LOCAL_CONVERSATION_OWNER_ID,
                source: "background",
                kind: ConversationKind::User,
                background_kind: Some(background_kind),
            },
        )
        .await
    }

    async fn create_conversation_record(
        &self,
        id: &str,
        title: &str,
        identity: ConversationIdentity<'_>,
    ) -> Result<Conversation> {
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT OR IGNORE INTO conversations \
             (id, title, created_at, updated_at, archived_at, kind, owner_id, source, background_kind) \
             VALUES (?1, ?2, ?3, ?3, NULL, ?4, ?5, ?6, ?7)",
        )
        .bind(id)
        .bind(title)
        .bind(now)
        .bind(identity.kind.as_str())
        .bind(identity.owner_id)
        .bind(identity.source)
        .bind(identity.background_kind)
        .execute(self.pool.as_ref())
        .await?;
        let conversation = self.get_conversation(id).await?;
        if conversation.owner_id != identity.owner_id
            || conversation.source != identity.source
            || conversation.kind != identity.kind
        {
            return Err(AppError::Validation(
                "conversation ID already belongs to a different identity".to_owned(),
            ));
        }
        Ok(conversation)
    }

    pub async fn create_owned_conversation(
        &self,
        owner_id: &str,
        source: &str,
        title: &str,
    ) -> Result<Conversation> {
        if owner_id == rushdino_common::models::LOCAL_CONVERSATION_OWNER_ID && source == "desktop" {
            return self
                .create_user_conversation_with_id(
                    rushdino_common::models::DESKTOP_CONVERSATION_ID,
                    "Main",
                    owner_id,
                    source,
                )
                .await;
        }
        let id = Uuid::new_v4().to_string();
        self.create_user_conversation_with_id(&id, title, owner_id, source)
            .await
    }

    /// History sent to `model` for the next turn. A model switch restarts the
    /// context at the last `SWITCH_CONTEXT_EXCHANGES` user turns; compaction
    /// restarts it at the kept messages behind a summary. The full transcript
    /// stays stored.
    pub async fn context_messages(&self, id: &str, model: &str) -> Result<Vec<Message>> {
        self.context_messages_with_policy(id, model, false).await
    }

    /// Automatic per-run selection keeps the current context and Epoch intact.
    pub(crate) async fn context_messages_with_policy(
        &self,
        id: &str,
        model: &str,
        preserve: bool,
    ) -> Result<Vec<Message>> {
        let row = sqlx::query(
            "SELECT context_model, context_start_id, context_summary FROM conversations WHERE id = ?1",
        )
        .bind(id)
        .fetch_optional(self.pool.as_ref())
        .await?
        .ok_or_else(|| AppError::NotFound(format!("conversation {id} not found")))?;
        let previous_model: Option<String> = row.get("context_model");
        let mut start_id: Option<String> = row.get("context_start_id");
        let mut summary: Option<String> = row.get("context_summary");
        if previous_model.as_deref() != Some(model) {
            let mut tx = self.pool.begin().await?;
            if !preserve
                && previous_model.is_some()
                && !legacy_model_alias(previous_model.as_deref(), model)
            {
                start_id = sqlx::query_scalar(
                    "SELECT id FROM messages WHERE conversation_id = ?1 AND role = 'user' \
                     ORDER BY created_at DESC LIMIT 1 OFFSET ?2",
                )
                .bind(id)
                .bind((SWITCH_CONTEXT_EXCHANGES - 1) as i64)
                .fetch_optional(&mut *tx)
                .await?;
                summary = None;
            }
            sqlx::query(
                "UPDATE conversations SET context_model = ?1, context_start_id = ?2, context_summary = ?3 WHERE id = ?4",
            )
            .bind(model)
            .bind(&start_id)
            .bind(&summary)
            .bind(id)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
        }

        let mut messages = match start_id.as_deref() {
            Some(start) => match self.messages_from(id, start).await? {
                Some(tail) => {
                    let mut context: Vec<Message> = summary
                        .as_deref()
                        .map(|summary| crate::compaction::summary_pair(summary).to_vec())
                        .unwrap_or_default();
                    context.extend(tail);
                    context
                }
                None => self.get_messages(id).await?,
            },
            None => self.get_messages(id).await?,
        };
        if id == rushdino_common::models::DESKTOP_CONVERSATION_ID {
            messages = crate::context::completed_tool_history(&messages);
        }
        Ok(messages)
    }

    /// The context a future turn with `model` would see, without changing the
    /// conversation's model binding or discarding its current summary.
    pub(crate) async fn context_messages_for_compaction(
        &self,
        id: &str,
        model: &str,
    ) -> Result<Vec<Message>> {
        self.context_snapshot(id, Some(model)).await
    }

    /// With no prospective model, reads the current context without a model-switch reset.
    pub(crate) async fn context_snapshot(
        &self,
        id: &str,
        model: Option<&str>,
    ) -> Result<Vec<Message>> {
        let row = sqlx::query(
            "SELECT context_model, context_start_id, context_summary FROM conversations WHERE id = ?1",
        )
        .bind(id)
        .fetch_optional(self.pool.as_ref())
        .await?
        .ok_or_else(|| AppError::NotFound(format!("conversation {id} not found")))?;
        let previous_model: Option<String> = row.get("context_model");
        let mut start_id: Option<String> = row.get("context_start_id");
        let mut summary: Option<String> = row.get("context_summary");
        if model.is_some_and(|model| {
            previous_model.as_deref() != Some(model)
                && previous_model.is_some()
                && !legacy_model_alias(previous_model.as_deref(), model)
        }) {
            start_id = sqlx::query_scalar(
                "SELECT id FROM messages WHERE conversation_id = ?1 AND role = 'user' \
                 ORDER BY created_at DESC LIMIT 1 OFFSET ?2",
            )
            .bind(id)
            .bind((SWITCH_CONTEXT_EXCHANGES - 1) as i64)
            .fetch_optional(self.pool.as_ref())
            .await?;
            summary = None;
        }

        let mut messages = match start_id.as_deref() {
            Some(start) => match self.messages_from(id, start).await? {
                Some(tail) => {
                    let mut context: Vec<Message> = summary
                        .as_deref()
                        .map(crate::compaction::summary_pair)
                        .map(|pair| pair.to_vec())
                        .unwrap_or_default();
                    context.extend(tail);
                    context
                }
                None => self.get_messages(id).await?,
            },
            None => self.get_messages(id).await?,
        };
        if id == rushdino_common::models::DESKTOP_CONVERSATION_ID {
            messages = crate::context::completed_tool_history(&messages);
        }
        Ok(messages)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn persist_context_compaction(
        &self,
        conversation_id: &str,
        model: &str,
        start_message_id: &str,
        summary: &str,
        idle: Option<(
            &str,
            &str,
            usize,
            &rushdino_common::config::AutoCompactionConfig,
        )>,
    ) -> Result<bool> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if let Some((provider, model, limit, settings)) = idle {
            if !crate::idle_compaction::eligible(
                &mut tx,
                conversation_id,
                provider,
                model,
                limit,
                Utc::now(),
                settings,
            )
            .await?
            {
                return Ok(false);
            }
        }
        let conversation_exists: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM conversations WHERE id = ?1)")
                .bind(conversation_id)
                .fetch_one(&mut *tx)
                .await?;
        if !conversation_exists {
            return Err(AppError::NotFound(format!(
                "conversation {conversation_id} not found"
            )));
        }
        let cursor_exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM messages WHERE conversation_id = ?1 AND id = ?2)",
        )
        .bind(conversation_id)
        .bind(start_message_id)
        .fetch_one(&mut *tx)
        .await?;
        if !cursor_exists {
            return Err(AppError::Conflict(
                "The conversation changed while its context was being compacted.".to_owned(),
            ));
        }

        sqlx::query(
            "UPDATE conversations SET context_model = ?1, context_start_id = ?2, \
             context_summary = ?3, updated_at = ?4, context_compacted_at = ?4 WHERE id = ?5",
        )
        .bind(model)
        .bind(start_message_id)
        .bind(summary)
        .bind(Utc::now().to_rfc3339())
        .bind(conversation_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(true)
    }

    pub async fn list_conversations(&self) -> Result<Vec<Conversation>> {
        self.list_owned_conversations("local").await
    }

    pub async fn list_owned_conversations(&self, owner_id: &str) -> Result<Vec<Conversation>> {
        let rows = sqlx::query(
            "SELECT id, title, created_at, updated_at, owner_id, source, kind \
             FROM conversations WHERE owner_id = ?1 AND kind = 'user' \
             ORDER BY updated_at DESC",
        )
        .bind(owner_id)
        .fetch_all(self.pool.as_ref())
        .await?;

        rows.into_iter().map(map_conversation).collect()
    }

    pub async fn list_agent_conversations(&self) -> Result<Vec<Conversation>> {
        let rows = sqlx::query(
            "SELECT id, title, created_at, updated_at, owner_id, source, kind FROM conversations \
             WHERE kind = 'agent' \
             ORDER BY updated_at DESC LIMIT 50",
        )
        .fetch_all(self.pool.as_ref())
        .await?;
        rows.into_iter().map(map_conversation).collect()
    }

    pub async fn get_conversation(&self, id: &str) -> Result<Conversation> {
        let row = sqlx::query(
            "SELECT id, title, created_at, updated_at, owner_id, source, kind \
             FROM conversations WHERE id = ?1",
        )
        .bind(id)
        .fetch_optional(self.pool.as_ref())
        .await?
        .ok_or_else(|| AppError::NotFound(format!("conversation {id} not found")))?;

        map_conversation(row)
    }

    pub async fn get_owned_conversation(&self, owner_id: &str, id: &str) -> Result<Conversation> {
        let row = sqlx::query(
            "SELECT id, title, created_at, updated_at, owner_id, source, kind \
             FROM conversations WHERE owner_id = ?1 AND id = ?2 AND kind = 'user'",
        )
        .bind(owner_id)
        .bind(id)
        .fetch_optional(self.pool.as_ref())
        .await?
        .ok_or_else(|| AppError::NotFound(format!("conversation {id} not found")))?;
        map_conversation(row)
    }

    pub async fn get_conversation_record(&self, id: &str) -> Result<ConversationRecord> {
        let row = sqlx::query(
            "SELECT id, title, created_at, updated_at, archived_at, owner_id, source, kind \
             FROM conversations WHERE id = ?1",
        )
        .bind(id)
        .fetch_optional(self.pool.as_ref())
        .await?
        .ok_or_else(|| AppError::NotFound(format!("conversation {id} not found")))?;

        let archived_at = row
            .try_get::<Option<String>, _>("archived_at")?
            .map(|value| rushdino_common::time::parse_rfc3339(value.as_str()))
            .transpose()?;
        let conversation = map_conversation(row)?;

        Ok(ConversationRecord {
            conversation,
            archived_at,
        })
    }

    pub async fn reset_conversation(&self, id: &str) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let updated = Utc::now().to_rfc3339();
        sqlx::query(
            "UPDATE conversation_feed_generations SET generation=? WHERE conversation_id=?",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(id)
        .execute(&mut *tx)
        .await?;
        sqlx::query("DELETE FROM user_notifications WHERE conversation_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM messages WHERE conversation_id = ?1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        let result = sqlx::query(
            "UPDATE conversations SET updated_at = ?1, context_compacted_at = ?1, context_start_id = NULL, context_summary = NULL WHERE id = ?2",
        )
        .bind(updated)
        .bind(id)
        .execute(&mut *tx)
        .await?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound(format!("conversation {id} not found")));
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn archive_conversation(&self, id: &str) -> Result<ConversationRecord> {
        let archived_at = Utc::now().to_rfc3339();
        let result =
            sqlx::query("UPDATE conversations SET archived_at = ?1, updated_at = ?1 WHERE id = ?2")
                .bind(&archived_at)
                .bind(id)
                .execute(self.pool.as_ref())
                .await?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound(format!("conversation {id} not found")));
        }
        self.get_conversation_record(id).await
    }

    pub async fn save_message(&self, conversation_id: &str, message: &Message) -> Result<()> {
        // FTS preparation may read shadow tables before the first message write.
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        self.insert_message(&mut tx, conversation_id, message, false)
            .await?;
        sqlx::query("UPDATE conversations SET updated_at = ?1 WHERE id = ?2")
            .bind(Utc::now().to_rfc3339())
            .bind(conversation_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub(crate) async fn insert_message(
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
    async fn messages_from(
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
             SELECT 'notification:'||n.id,'assistant',n.text,NULL,NULL,'markdown',NULL,\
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

#[cfg(test)]
#[path = "conversation_tests.rs"]
mod tests;

fn legacy_model_alias(previous: Option<&str>, canonical: &str) -> bool {
    canonical
        .split_once('/')
        .is_some_and(|(_, model)| previous == Some(model))
}

#[cfg(test)]
#[path = "conversation_model_tests.rs"]
mod model_tests;

#[cfg(test)]
#[path = "conversation_anthropic_tests.rs"]
mod anthropic_tests;
