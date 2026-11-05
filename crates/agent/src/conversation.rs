use std::sync::Arc;

use chrono::Utc;
use sqlx::{Row, SqliteConnection, SqlitePool};
use uuid::Uuid;

use crate::conversation_mapper::{map_conversation, map_message, role_to_str};
use rushdino_common::{
    models::{Conversation, ConversationKind, Message, ToolCall},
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

    pub async fn list_project_conversations(
        &self,
        owner_id: &str,
        project_id: &str,
    ) -> Result<Vec<Conversation>> {
        let rows = sqlx::query(
            "SELECT id, title, created_at, updated_at, owner_id, source, kind, project_id \
             FROM conversations WHERE owner_id = ?1 AND kind = 'user' AND project_id = ?2 \
             ORDER BY updated_at DESC",
        )
        .bind(owner_id)
        .bind(project_id)
        .fetch_all(self.pool.as_ref())
        .await?;
        rows.into_iter().map(map_conversation).collect()
    }

    /// History sent to `model` for the next turn. A model switch restarts the
    /// context at the last `SWITCH_CONTEXT_EXCHANGES` user turns; compaction
    /// restarts it at the kept messages behind a summary. The full transcript
    /// stays stored.
    pub async fn context_messages(&self, id: &str, model: &str) -> Result<Vec<Message>> {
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
            if previous_model.is_some() && !legacy_model_alias(previous_model.as_deref(), model) {
                sqlx::query("DELETE FROM conversation_epochs WHERE conversation_id = ?")
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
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
        if previous_model.as_deref() != Some(model)
            && previous_model.is_some()
            && !legacy_model_alias(previous_model.as_deref(), model)
        {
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
        variant: crate::epoch::PromptVariant,
        fresh: Option<crate::epoch::EpochSnapshot>,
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

        if let Some(fresh) = fresh {
            crate::epoch::EpochStore::rebind_conversation_on(
                &mut tx,
                conversation_id,
                variant,
                fresh,
            )
            .await?;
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
            "SELECT id, title, created_at, updated_at, owner_id, source, kind, project_id \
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
            "SELECT id, title, created_at, updated_at, owner_id, source, kind, project_id FROM conversations \
             WHERE kind = 'agent' \
             ORDER BY updated_at DESC LIMIT 50",
        )
        .fetch_all(self.pool.as_ref())
        .await?;
        rows.into_iter().map(map_conversation).collect()
    }

    pub async fn get_conversation(&self, id: &str) -> Result<Conversation> {
        let row = sqlx::query(
            "SELECT id, title, created_at, updated_at, owner_id, source, kind, project_id \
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
            "SELECT id, title, created_at, updated_at, owner_id, source, kind, project_id \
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
            "SELECT id, title, created_at, updated_at, archived_at, owner_id, source, kind, project_id \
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

    pub async fn delete_conversation(&self, id: &str) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let has_durable_workflow: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM works WHERE conversation_id = ?1)")
                .bind(id)
                .fetch_one(&mut *tx)
                .await?;
        if has_durable_workflow {
            return Err(AppError::Validation(
                "conversation cannot be deleted because durable Workflow references it".to_owned(),
            ));
        }

        let deleted = sqlx::query("DELETE FROM conversations WHERE id = ?1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        if deleted.rows_affected() == 0 {
            return Err(AppError::NotFound(format!("conversation {id} not found")));
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn reset_conversation(&self, id: &str) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let updated = Utc::now().to_rfc3339();
        sqlx::query("DELETE FROM user_notifications WHERE conversation_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM messages WHERE conversation_id = ?1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM conversation_epochs WHERE conversation_id = ?")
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
            "INSERT INTO messages (id, conversation_id, role, content, tool_calls, rich_content, thinking, created_at, rich_content_encoding) SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9 WHERE NOT EXISTS (SELECT 1 FROM messages WHERE id=?1 AND conversation_id=?2)"
        } else {
            "INSERT INTO messages (id, conversation_id, role, content, tool_calls, rich_content, thinking, created_at, rich_content_encoding) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)"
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
            "SELECT id, role, content, tool_calls, rich_content, rich_content_encoding, thinking, created_at \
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
        let rows = sqlx::query(
            "SELECT id, role, content, tool_calls, rich_content, rich_content_encoding, thinking, created_at FROM messages WHERE conversation_id = ?1 ORDER BY created_at ASC",
        )
        .bind(conversation_id)
        .fetch_all(self.pool.as_ref())
        .await?;

        rows.into_iter().map(map_message).collect()
    }

    /// Read one operator message without loading the whole transcript.
    pub async fn get_owned_message(
        &self,
        owner_id: &str,
        conversation_id: &str,
        message_id: &str,
    ) -> Result<Message> {
        let row = sqlx::query(
            "SELECT m.id, m.role, m.content, m.tool_calls, m.rich_content, \
             m.rich_content_encoding, m.thinking, m.created_at FROM messages m \
             JOIN conversations c ON c.id=m.conversation_id \
             WHERE m.id=? AND c.id=? AND c.owner_id=? AND c.kind='user'",
        )
        .bind(message_id)
        .bind(conversation_id)
        .bind(owner_id)
        .fetch_optional(self.pool.as_ref())
        .await?
        .ok_or_else(|| AppError::NotFound("message not found".into()))?;
        map_message(row)
    }

    pub async fn save_tool_log(
        &self,
        message_id: &str,
        call: &ToolCall,
        result: &str,
        is_error: bool,
        duration_ms: i64,
        success: bool,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO tool_logs \
             (id, message_id, tool_name, arguments, result, is_error, created_at, duration_ms, success) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(message_id)
        .bind(&call.name)
        .bind(call.arguments.to_string())
        .bind(result)
        .bind(i64::from(is_error))
        .bind(Utc::now().to_rfc3339())
        .bind(duration_ms)
        .bind(i64::from(success))
        .execute(self.pool.as_ref())
        .await?;

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rushdino_common::models::{Message, Role};

    use super::*;

    #[tokio::test]
    async fn context_starts_at_its_cursor_and_a_model_switch_keeps_eight_user_turns() {
        let manager = setup_manager().await;
        let conversation = manager
            .create_conversation_with_id("conv-context", "Context")
            .await
            .expect("create conversation");
        let start = chrono::Utc::now() - chrono::Duration::seconds(100);
        for turn in 0..12 {
            for (offset, role) in [(0, Role::User), (1, Role::Assistant)] {
                let mut message =
                    Message::new(format!("m{turn:02}-{offset}"), role, format!("turn {turn}"));
                message.created_at = start + chrono::Duration::seconds(turn * 2 + offset);
                manager
                    .save_message(&conversation.id, &message)
                    .await
                    .expect("save");
            }
        }
        let ids = |messages: &[Message]| -> Vec<String> {
            messages.iter().map(|m| m.id.clone()).collect()
        };

        // First use binds the model and returns everything.
        let all = manager
            .context_messages(&conversation.id, "p/a")
            .await
            .unwrap();
        assert_eq!(all.len(), 24);

        // A cursor and summary from compaction: summary pair, then the cursor onward.
        sqlx::query("UPDATE conversations SET context_start_id='m10-0', context_summary='earlier' WHERE id=?")
            .bind(&conversation.id)
            .execute(manager.pool.as_ref())
            .await
            .unwrap();
        let compacted = manager
            .context_messages(&conversation.id, "p/a")
            .await
            .unwrap();
        assert_eq!(compacted.len(), 2 + 4);
        assert!(compacted[0].content.contains("earlier"));
        assert_eq!(ids(&compacted[2..]), ["m10-0", "m10-1", "m11-0", "m11-1"]);

        // A missing cursor message falls back to the whole history without the summary.
        sqlx::query("UPDATE conversations SET context_start_id='gone' WHERE id=?")
            .bind(&conversation.id)
            .execute(manager.pool.as_ref())
            .await
            .unwrap();
        assert_eq!(
            manager
                .context_messages(&conversation.id, "p/a")
                .await
                .unwrap()
                .len(),
            24
        );

        // Switching models keeps the last eight user turns and drops the summary.
        let switched = manager
            .context_messages(&conversation.id, "p/b")
            .await
            .unwrap();
        assert_eq!(switched.first().unwrap().id, "m04-0");
        assert_eq!(switched.len(), 16);
    }

    async fn setup_manager() -> ConversationManager {
        let pool = SqlitePool::connect(":memory:").await.expect("memory db");
        rushdino_common::db::run_migrations(&pool)
            .await
            .expect("run migrations");
        ConversationManager::new(Arc::new(pool))
    }

    #[tokio::test]
    async fn reset_preserves_conversation_record() {
        let manager = setup_manager().await;
        let conversation = manager
            .create_conversation_with_id("conv-example", "Example")
            .await
            .expect("create conversation");
        manager
            .save_message(
                &conversation.id,
                &Message {
                    id: Uuid::new_v4().to_string(),
                    role: Role::User,
                    content: "hello".to_owned(),
                    tool_calls: None,
                    rich_content: None,
                    thinking: None,
                    trace_id: None,
                    cache_breakpoint: None,
                    is_ephemeral: None,
                    system_layers: None,
                    created_at: Utc::now(),
                },
            )
            .await
            .expect("save message");

        let pool = manager.pool();
        let mut connection = pool.acquire().await.unwrap();
        rushdino_common::user_notifications::publish_progress(
            &mut connection,
            &conversation.id,
            "run-1",
            "working",
        )
        .await
        .unwrap();
        drop(connection);
        manager
            .reset_conversation(&conversation.id)
            .await
            .expect("reset conversation");
        let count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM user_notifications WHERE conversation_id=?")
                .bind(&conversation.id)
                .fetch_one(pool.as_ref())
                .await
                .unwrap();
        assert_eq!(count, 0);
        let messages = manager
            .get_messages(&conversation.id)
            .await
            .expect("read messages after reset");
        assert!(messages.is_empty());

        let record = manager
            .get_conversation_record(&conversation.id)
            .await
            .expect("record survives reset");
        assert_eq!(record.conversation.id, conversation.id);
    }

    #[tokio::test]
    async fn user_and_agent_conversations_use_explicit_kinds() {
        let manager = setup_manager().await;
        manager
            .create_user_conversation_with_id("desktop-extra", "Desktop extra", "local", "desktop")
            .await
            .expect("create explicit user conversation");
        manager
            .create_agent_conversation_with_id("cron-job-1", "Scheduled task")
            .await
            .expect("create explicit agent conversation");

        let user = manager.list_conversations().await.expect("list user");
        let user_ids: Vec<&str> = user.iter().map(|c| c.id.as_str()).collect();
        assert!(user_ids.contains(&"desktop"));
        assert!(user_ids.contains(&"desktop-extra"));
        assert_eq!(user.len(), 2);
        let agent = manager
            .list_agent_conversations()
            .await
            .expect("list agent");
        assert_eq!(
            agent.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
            vec!["cron-job-1"]
        );
    }

    #[tokio::test]
    async fn delete_conversation_preserves_provenance_referenced_by_durable_workflows() {
        let manager = setup_manager().await;
        let conversation = manager
            .create_user_conversation_with_id("work-source", "Workflow source", "local", "desktop")
            .await
            .expect("create source conversation");
        sqlx::query(
            "INSERT INTO works (
                work_id, owner_id, command_id, request, objective, criteria_json,
                conversation_id, admission_json, budget_limits_json, deadline_at,
                state, reason, work_version, event_cursor, revision_id, created_at, updated_at
             ) VALUES (
                'work-1', 'local', 'command-1', 'request', NULL, '[]', ?1, '{}',
                '{}', '2099-01-01T00:00:00Z', 'completed', '', 1, 1,
                NULL, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z'
             )",
        )
        .bind(&conversation.id)
        .execute(manager.pool.as_ref())
        .await
        .expect("insert completed durable work");

        let err = manager
            .delete_conversation(&conversation.id)
            .await
            .expect_err("durable work reference prevents deletion");
        assert!(matches!(err, AppError::Validation(_)));
        assert_eq!(
            manager
                .get_conversation(&conversation.id)
                .await
                .expect("conversation remains")
                .id,
            conversation.id
        );
    }

    #[tokio::test]
    async fn save_tool_log_records_duration_and_success() {
        use rushdino_common::models::ToolCall;

        let pool = SqlitePool::connect(":memory:").await.expect("memory db");
        rushdino_common::db::run_migrations(&pool)
            .await
            .expect("run migrations");
        let manager = ConversationManager::new(Arc::new(pool.clone()));

        let conv = manager
            .create_conversation_with_id("conv-obs-test", "obs-test")
            .await
            .expect("create conversation");

        let msg_id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO messages (id, conversation_id, role, content, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )
        .bind(&msg_id)
        .bind(&conv.id)
        .bind("tool")
        .bind("placeholder")
        .bind(Utc::now().to_rfc3339())
        .execute(&pool)
        .await
        .expect("insert message");

        let call = ToolCall {
            id: Uuid::new_v4().to_string(),
            name: "bash".to_owned(),
            arguments: serde_json::json!({"command": "echo hello"}),
        };

        manager
            .save_tool_log(&msg_id, &call, "hello\n", false, 123, true)
            .await
            .expect("save_tool_log with duration and success");

        let row = sqlx::query("SELECT duration_ms, success FROM tool_logs WHERE message_id = ?1")
            .bind(&msg_id)
            .fetch_one(&pool)
            .await
            .expect("fetch tool log");

        assert_eq!(row.get::<Option<i64>, _>("duration_ms"), Some(123));
        assert_eq!(row.get::<i64, _>("success"), 1);
    }
}

fn legacy_model_alias(previous: Option<&str>, canonical: &str) -> bool {
    canonical
        .split_once('/')
        .is_some_and(|(_, model)| previous == Some(model))
}

#[cfg(test)]
#[path = "conversation_model_tests.rs"]
mod model_tests;
