use std::sync::Arc;

use rushdino_common::{AppError, Result};
use sqlx::Row;

use crate::{
    background_scope::BackgroundKind, engine::AgentEngine, engine_bootstrap::title_from,
    runtime::RunSnapshot, tool_registry::SessionToolContext,
};

impl AgentEngine {
    pub async fn start_background_action(
        self: &Arc<Self>,
        message: &str,
        title: Option<&str>,
        project_id: Option<&str>,
        kind: Option<&str>,
    ) -> Result<RunSnapshot> {
        if message.trim().is_empty() {
            return Err(AppError::Validation(
                "Background action requires a nonempty message".into(),
            ));
        }
        if let Some(project) = project_id {
            if kind.is_some() {
                return Err(AppError::Validation(
                    "A Project action takes no kind".into(),
                ));
            }
            return self
                .project_requests
                .enqueue_background(project, message, title)
                .await;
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
        match self
            .submit_local_http_run(&conversation.id, &conversation.id, message, true)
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
    /// conversation, including a Project's session. A general session with
    /// no valid kind is an error, never a wider tool scope.
    pub(crate) async fn background_kind(
        &self,
        conversation_id: &str,
    ) -> Result<Option<BackgroundKind>> {
        let Some(row) =
            sqlx::query("SELECT source, project_id, background_kind FROM conversations WHERE id=?")
                .bind(conversation_id)
                .fetch_optional(self.pool.as_ref())
                .await?
        else {
            return Ok(None);
        };
        if row.try_get::<String, _>("source")? != "background"
            || row.try_get::<Option<String>, _>("project_id")?.is_some()
        {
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
        let ids: Vec<String> = sqlx::query_scalar("SELECT r.id FROM runtime_runs r JOIN conversations c ON c.id=r.session_id WHERE c.owner_id='local' AND c.kind='user' AND c.source='background' ORDER BY r.created_at DESC, r.id DESC LIMIT ?")
            .bind(limit.clamp(1, 200)).fetch_all(self.pool.as_ref()).await?;
        let mut runs = Vec::with_capacity(ids.len());
        for id in ids {
            runs.push(self.runtime.get_run(&id).await?);
        }
        Ok(runs)
    }
}
