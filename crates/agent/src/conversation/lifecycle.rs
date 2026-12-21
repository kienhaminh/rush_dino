use chrono::Utc;
use sqlx::Row;
use uuid::Uuid;

use crate::conversation_mapper::map_conversation;
use rushdino_common::{
    models::{Conversation, ConversationKind},
    AppError, Result,
};

use super::{ConversationManager, ConversationRecord};

struct ConversationIdentity<'a> {
    owner_id: &'a str,
    source: &'a str,
    kind: ConversationKind,
    background_kind: Option<&'a str>,
}

impl ConversationManager {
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

    /// Creates an ephemeral child conversation owned by a subagent run, linked to
    /// `parent_id` so ownership and cleanup stay anchored to the parent conversation.
    pub async fn create_subagent_conversation(
        &self,
        id: &str,
        title: &str,
        parent_id: &str,
    ) -> Result<Conversation> {
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT OR IGNORE INTO conversations \
             (id, title, parent_id, created_at, updated_at, archived_at, kind, owner_id, source, background_kind) \
             VALUES (?1, ?2, ?3, ?4, ?4, NULL, ?5, 'local', 'subagent', NULL)",
        )
        .bind(id)
        .bind(title)
        .bind(parent_id)
        .bind(now)
        .bind(ConversationKind::Agent.as_str())
        .execute(self.pool.as_ref())
        .await?;
        self.get_conversation(id).await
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
        sqlx::query("DELETE FROM operator_run_sources WHERE run_id IN (SELECT id FROM runtime_runs WHERE conversation_id = ?)")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM messages WHERE conversation_id = ?1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        if id == rushdino_common::models::DESKTOP_CONVERSATION_ID {
            sqlx::query(
                "INSERT INTO fresh_install_bootstrap (singleton, state, turns_used, updated_at) \
                 VALUES (1, 'completed', 0, ?1) \
                 ON CONFLICT(singleton) DO UPDATE SET state = 'completed', updated_at = excluded.updated_at",
            )
            .bind(&updated)
            .execute(&mut *tx)
            .await?;
        }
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
        self.notify_commit(id);
        Ok(())
    }
}
