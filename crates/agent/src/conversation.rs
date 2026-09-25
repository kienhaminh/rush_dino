use std::sync::Arc;

use chrono::Utc;
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use crate::conversation_mapper::{map_conversation, map_message, role_to_str};
use rushdino_common::{
    models::{Conversation, ConversationKind, Message, ToolCall},
    AppError, Result,
};

#[derive(Debug, Clone)]
pub struct ConversationRecord {
    pub conversation: Conversation,
    pub archived_at: Option<chrono::DateTime<Utc>>,
}

struct ConversationIdentity<'a> {
    owner_id: &'a str,
    source: &'a str,
    external_chat_id: &'a str,
    external_thread_id: &'a str,
    kind: ConversationKind,
}

pub struct ConversationManager {
    pool: Arc<SqlitePool>,
}

impl ConversationManager {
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
                external_chat_id: "",
                external_thread_id: "",
                kind: ConversationKind::Agent,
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
                external_chat_id: "",
                external_thread_id: "",
                kind: ConversationKind::User,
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
             (id, title, created_at, updated_at, archived_at, kind, owner_id, source, \
              external_chat_id, external_thread_id) \
             VALUES (?1, ?2, ?3, ?3, NULL, ?4, ?5, ?6, ?7, ?8)",
        )
        .bind(id)
        .bind(title)
        .bind(now)
        .bind(identity.kind.as_str())
        .bind(identity.owner_id)
        .bind(identity.source)
        .bind(identity.external_chat_id)
        .bind(identity.external_thread_id)
        .execute(self.pool.as_ref())
        .await?;
        let conversation = self.get_conversation(id).await?;
        if conversation.owner_id != identity.owner_id
            || conversation.source != identity.source
            || conversation.kind != identity.kind
            || conversation.external_chat_id.as_deref().unwrap_or_default()
                != identity.external_chat_id
            || conversation
                .external_thread_id
                .as_deref()
                .unwrap_or_default()
                != identity.external_thread_id
        {
            return Err(AppError::Validation(
                "conversation ID already belongs to a different identity".to_owned(),
            ));
        }
        Ok(conversation)
    }

    /// Resolve or create a user conversation from a trusted transport identity.
    /// The caller derives these fields from its authenticated adapter, never
    /// from an arbitrary client-provided conversation ID.
    pub async fn get_or_create_channel_conversation(
        &self,
        owner_id: &str,
        source: &str,
        external_chat_id: &str,
        external_thread_id: Option<&str>,
        title: &str,
    ) -> Result<Conversation> {
        if owner_id.trim().is_empty()
            || source.trim().is_empty()
            || external_chat_id.trim().is_empty()
        {
            return Err(AppError::Validation(
                "conversation owner, source, and external chat ID are required".to_owned(),
            ));
        }
        let thread_id = external_thread_id.unwrap_or_default();
        let row = sqlx::query(
            "SELECT id FROM conversations \
             WHERE owner_id = ?1 AND source = ?2 AND external_chat_id = ?3 \
               AND external_thread_id = ?4 AND kind = 'user'",
        )
        .bind(owner_id)
        .bind(source)
        .bind(external_chat_id)
        .bind(thread_id)
        .fetch_optional(self.pool.as_ref())
        .await?;
        if let Some(row) = row {
            let id: String = row.try_get("id")?;
            return self.get_conversation(&id).await;
        }

        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT OR IGNORE INTO conversations \
             (id, title, created_at, updated_at, archived_at, kind, owner_id, source, \
              external_chat_id, external_thread_id) \
             VALUES (?1, ?2, ?3, ?3, NULL, 'user', ?4, ?5, ?6, ?7)",
        )
        .bind(&id)
        .bind(title)
        .bind(now)
        .bind(owner_id)
        .bind(source)
        .bind(external_chat_id)
        .bind(thread_id)
        .execute(self.pool.as_ref())
        .await?;

        let row = sqlx::query(
            "SELECT id FROM conversations \
             WHERE owner_id = ?1 AND source = ?2 AND external_chat_id = ?3 \
               AND external_thread_id = ?4 AND kind = 'user'",
        )
        .bind(owner_id)
        .bind(source)
        .bind(external_chat_id)
        .bind(thread_id)
        .fetch_one(self.pool.as_ref())
        .await?;
        let id: String = row.try_get("id")?;
        self.get_conversation(&id).await
    }

    pub async fn create_owned_conversation(
        &self,
        owner_id: &str,
        source: &str,
        title: &str,
    ) -> Result<Conversation> {
        let id = Uuid::new_v4().to_string();
        self.create_user_conversation_with_id(&id, title, owner_id, source)
            .await
    }

    /// Read history only after the conversation has been explicitly created.
    pub async fn ensure_conversation(
        &self,
        id: &str,
        _title: &str,
    ) -> Result<Vec<rushdino_common::models::Message>> {
        self.get_conversation(id).await?;
        self.get_messages(id).await
    }

    pub async fn list_conversations(&self) -> Result<Vec<Conversation>> {
        self.list_owned_conversations("local").await
    }

    pub async fn list_owned_conversations(&self, owner_id: &str) -> Result<Vec<Conversation>> {
        let rows = sqlx::query(
            "SELECT id, title, created_at, updated_at, owner_id, source, kind, \
                    external_chat_id, external_thread_id \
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
            "SELECT id, title, created_at, updated_at, owner_id, source, kind, \
                    external_chat_id, external_thread_id FROM conversations \
             WHERE kind = 'agent' \
             ORDER BY updated_at DESC LIMIT 50",
        )
        .fetch_all(self.pool.as_ref())
        .await?;
        rows.into_iter().map(map_conversation).collect()
    }

    pub async fn get_conversation(&self, id: &str) -> Result<Conversation> {
        let row = sqlx::query(
            "SELECT id, title, created_at, updated_at, owner_id, source, kind, \
                    external_chat_id, external_thread_id \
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
            "SELECT id, title, created_at, updated_at, owner_id, source, kind, \
                    external_chat_id, external_thread_id \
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
            "SELECT id, title, created_at, updated_at, archived_at, owner_id, source, kind, \
                    external_chat_id, external_thread_id \
             FROM conversations WHERE id = ?1",
        )
        .bind(id)
        .fetch_optional(self.pool.as_ref())
        .await?
        .ok_or_else(|| AppError::NotFound(format!("conversation {id} not found")))?;

        let archived_at = row
            .try_get::<Option<String>, _>("archived_at")?
            .map(|value| crate::conversation_mapper::parse_ts(value.as_str()))
            .transpose()?;
        let conversation = map_conversation(row)?;

        Ok(ConversationRecord {
            conversation,
            archived_at,
        })
    }

    pub async fn delete_conversation(&self, id: &str) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let has_durable_work: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM orchestration_works WHERE conversation_id = ?1)",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        if has_durable_work {
            return Err(AppError::Validation(
                "conversation cannot be deleted because durable Work references it".to_owned(),
            ));
        }

        let deleted = sqlx::query("DELETE FROM conversations WHERE id = ?1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        if deleted.rows_affected() == 0 {
            return Err(AppError::NotFound(format!("conversation {id} not found")));
        }
        sqlx::query("DELETE FROM gateway_sessions WHERE conversation_id = ?1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Delete specific messages by ID from a conversation. Used to persist compaction: when the
    /// react loop compacts old messages into a summary, the original rows are removed here.
    pub async fn delete_messages_by_ids(
        &self,
        conversation_id: &str,
        ids: &[String],
    ) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let placeholders = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
        let sql =
            format!("DELETE FROM messages WHERE conversation_id = ? AND id IN ({placeholders})");
        let mut q = sqlx::query(&sql).bind(conversation_id);
        for id in ids {
            q = q.bind(id.as_str());
        }
        q.execute(self.pool.as_ref()).await?;
        Ok(())
    }

    pub async fn reset_conversation(&self, id: &str) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let updated = Utc::now().to_rfc3339();
        sqlx::query("DELETE FROM messages WHERE conversation_id = ?1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        let result = sqlx::query("UPDATE conversations SET updated_at = ?1 WHERE id = ?2")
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
        let tool_calls = message
            .tool_calls
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| AppError::Validation(format!("invalid tool_calls JSON: {e}")))?;
        let rich_content = message
            .rich_content
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| AppError::Validation(format!("invalid rich_content JSON: {e}")))?;

        sqlx::query(
            "INSERT INTO messages (id, conversation_id, role, content, tool_calls, rich_content, thinking, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        )
        .bind(&message.id)
        .bind(conversation_id)
        .bind(role_to_str(&message.role))
        .bind(&message.content)
        .bind(tool_calls)
        .bind(rich_content)
        .bind(&message.thinking)
        .bind(message.created_at.to_rfc3339())
        .execute(self.pool.as_ref())
        .await?;

        sqlx::query("UPDATE conversations SET updated_at = ?1 WHERE id = ?2")
            .bind(Utc::now().to_rfc3339())
            .bind(conversation_id)
            .execute(self.pool.as_ref())
            .await?;

        Ok(())
    }

    pub async fn get_messages(&self, conversation_id: &str) -> Result<Vec<Message>> {
        let rows = sqlx::query(
            "SELECT id, role, content, tool_calls, rich_content, thinking, created_at FROM messages WHERE conversation_id = ?1 ORDER BY created_at ASC",
        )
        .bind(conversation_id)
        .fetch_all(self.pool.as_ref())
        .await?;

        rows.into_iter().map(map_message).collect()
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
                    created_at: Utc::now(),
                },
            )
            .await
            .expect("save message");

        manager
            .reset_conversation(&conversation.id)
            .await
            .expect("reset conversation");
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
        assert!(user_ids.contains(&"main"));
        assert!(user_ids.contains(&"desktop"));
        assert!(user_ids.contains(&"mobile"));
        assert!(user_ids.contains(&"desktop-extra"));
        assert_eq!(user.len(), 4);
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
    async fn channel_identity_reuses_conversation_but_separates_source_chat_thread_and_owner() {
        let manager = setup_manager().await;
        let telegram = manager
            .get_or_create_channel_conversation("local", "telegram", "chat-42", None, "Telegram")
            .await
            .expect("telegram conversation");
        let reconnect = manager
            .get_or_create_channel_conversation("local", "telegram", "chat-42", None, "Telegram")
            .await
            .expect("telegram reconnect");
        let topic = manager
            .get_or_create_channel_conversation(
                "local",
                "telegram",
                "chat-42",
                Some("topic-8"),
                "Telegram topic",
            )
            .await
            .expect("telegram topic");
        let discord = manager
            .get_or_create_channel_conversation("local", "discord", "chat-42", None, "Discord")
            .await
            .expect("discord conversation");
        let other_owner = manager
            .get_or_create_channel_conversation("other", "telegram", "chat-42", None, "Telegram")
            .await
            .expect("other owner conversation");

        assert_eq!(telegram.id, reconnect.id);
        assert_ne!(telegram.id, topic.id);
        assert_ne!(telegram.id, discord.id);
        assert_ne!(telegram.id, other_owner.id);
        assert_eq!(telegram.source, "telegram");
        assert_eq!(telegram.external_chat_id.as_deref(), Some("chat-42"));
        assert_eq!(topic.external_thread_id.as_deref(), Some("topic-8"));
        assert!(manager
            .get_owned_conversation("other", &telegram.id)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn ensure_conversation_does_not_classify_arbitrary_ids() {
        let manager = setup_manager().await;
        assert!(manager
            .ensure_conversation("arbitrary-id", "Untrusted")
            .await
            .is_err());
        assert!(manager.get_conversation("arbitrary-id").await.is_err());
    }

    #[tokio::test]
    async fn delete_conversation_preserves_provenance_referenced_by_durable_work() {
        let manager = setup_manager().await;
        let conversation = manager
            .create_user_conversation_with_id("work-source", "Work source", "local", "desktop")
            .await
            .expect("create source conversation");
        sqlx::query(
            "INSERT INTO orchestration_works (
                work_id, owner_id, command_id, request, objective, criteria_json,
                workspace_profile_id, base_ref, base_commit, scope_profile_id,
                budget_profile_id, conversation_id, policy_snapshot_json,
                budget_limits_json, deadline_at, state, reason, work_version,
                event_cursor, run_id, revision_id, created_at, updated_at
             ) VALUES (
                'work-1', 'local', 'command-1', 'request', NULL, '[]',
                'workspace', 'main', 'commit', 'scope', 'budget', ?1, '{}',
                '{}', '2099-01-01T00:00:00Z', 'completed', '', 1, 1, NULL,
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
