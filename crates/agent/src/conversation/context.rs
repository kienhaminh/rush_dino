use chrono::Utc;
use sqlx::Row;

use rushdino_common::{models::Message, AppError, Result};

use super::{ConversationManager, SWITCH_CONTEXT_EXCHANGES};

impl ConversationManager {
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
}

pub(super) fn legacy_model_alias(previous: Option<&str>, canonical: &str) -> bool {
    canonical
        .split_once('/')
        .is_some_and(|(_, model)| previous == Some(model))
}
