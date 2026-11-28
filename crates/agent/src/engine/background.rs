use std::sync::Arc;

use rushdino_common::{AppError, Result};
use sqlx::Row;

use super::{bootstrap::title_from, AgentEngine};
use crate::{
    background_scope::BackgroundKind, runtime::RunSnapshot, tool_registry::SessionToolContext,
};

impl AgentEngine {
    pub async fn start_background_action(
        self: &Arc<Self>,
        message: &str,
        title: Option<&str>,
        kind: Option<&str>,
    ) -> Result<RunSnapshot> {
        if message.trim().is_empty() {
            return Err(AppError::Validation(
                "Background action requires a nonempty message".into(),
            ));
        }
        let kind = BackgroundKind::parse(kind.ok_or_else(|| {
            AppError::Validation("A general background action requires a kind".into())
        })?)?;
        if self.background_tooling(kind).pool_tools().is_empty() {
            return Err(AppError::Validation(format!(
                "No tool for a {} is enabled",
                kind.as_str()
            )));
        }
        let title = title
            .filter(|value| !value.trim().is_empty())
            .map(title_from)
            .unwrap_or_else(|| title_from(message));
        let conversation = self
            .conversation
            .create_background_conversation(title, kind.as_str())
            .await?;
        say_delegation_unavailable(&self.conversation, &conversation.id).await?;
        match self
            .submit_background_run(&conversation.id, &conversation.id, message)
            .await
        {
            Ok((run, _result)) => Ok(run),
            Err(error) => {
                sqlx::query("DELETE FROM conversations WHERE id=? AND NOT EXISTS (SELECT 1 FROM runtime_runs WHERE session_id=?)")
                    .bind(&conversation.id).bind(&conversation.id).execute(self.pool.as_ref()).await?;
                Err(error)
            }
        }
    }

    pub(crate) fn background_tooling(&self, kind: BackgroundKind) -> SessionToolContext {
        kind.tooling(&self.session_ctx)
    }

    /// The kind of a general background session; `None` for any other
    /// conversation. A background session with
    /// no valid kind is an error, never a wider tool scope.
    pub(crate) async fn background_kind(
        &self,
        conversation_id: &str,
    ) -> Result<Option<BackgroundKind>> {
        let Some(row) = sqlx::query("SELECT source, background_kind FROM conversations WHERE id=?")
            .bind(conversation_id)
            .fetch_optional(self.pool.as_ref())
            .await?
        else {
            return Ok(None);
        };
        if row.try_get::<String, _>("source")? != "background" {
            return Ok(None);
        }
        let kind: Option<String> = row.try_get("background_kind")?;
        match kind {
            Some(kind) => BackgroundKind::parse(&kind).map(Some),
            None => Err(AppError::Validation(
                "Background session has no action kind".into(),
            )),
        }
    }

    pub async fn list_background_actions(&self, limit: i64) -> Result<Vec<RunSnapshot>> {
        list_background_actions_in(self.pool.as_ref(), self.runtime.as_ref(), limit).await
    }
}

pub const DELEGATION_UNAVAILABLE: &str = "Delegation was not available.";

pub async fn say_delegation_unavailable(
    conversation: &crate::conversation::ConversationManager,
    conversation_id: &str,
) -> Result<()> {
    let id = format!("delegation-unavailable-{conversation_id}");
    let exists: i64 = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM messages WHERE id=? AND conversation_id=?)",
    )
    .bind(&id)
    .bind(conversation_id)
    .fetch_one(conversation.pool().as_ref())
    .await?;
    if exists == 0 {
        let message = rushdino_common::models::Message::new(
            id,
            rushdino_common::models::Role::Assistant,
            DELEGATION_UNAVAILABLE.to_owned(),
        );
        conversation.save_message(conversation_id, &message).await?;
    }
    Ok(())
}

pub async fn list_background_actions_in(
    pool: &sqlx::SqlitePool,
    runtime: &crate::runtime::AgentRuntime,
    limit: i64,
) -> Result<Vec<RunSnapshot>> {
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT r.id FROM runtime_runs r \
         LEFT JOIN conversations c ON c.id=r.session_id \
         WHERE (c.owner_id='local' AND c.kind='user' AND c.source='background') \
            OR r.parent_session_id IS NOT NULL \
            OR c.parent_id IS NOT NULL \
            OR r.source LIKE 'tool:%' \
         ORDER BY r.created_at DESC, r.id DESC \
         LIMIT ?",
    )
    .bind(limit.clamp(1, 200))
    .fetch_all(pool)
    .await?;
    let mut runs = Vec::with_capacity(ids.len());
    for id in ids {
        let mut snapshot = runtime.get_run(&id).await?;
        if let Some(parent_id) = &snapshot.parent_session_id {
            let parent_title: Option<String> =
                if parent_id == rushdino_common::models::DESKTOP_CONVERSATION_ID {
                    Some("Desktop Chat".to_owned())
                } else {
                    sqlx::query_scalar("SELECT title FROM conversations WHERE id = ?")
                        .bind(parent_id)
                        .fetch_optional(pool)
                        .await
                        .ok()
                        .flatten()
                };
            snapshot.parent_title = parent_title;
        }
        runs.push(snapshot);
    }
    Ok(runs)
}

#[cfg(test)]
#[path = "background_tests.rs"]
mod tests;
