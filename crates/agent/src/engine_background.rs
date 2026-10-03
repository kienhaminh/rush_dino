use std::sync::Arc;

use rushdino_common::{AppError, Result};

use crate::{engine::AgentEngine, engine_bootstrap::title_from, runtime::RunSnapshot};

impl AgentEngine {
    pub async fn start_background_action(
        self: &Arc<Self>,
        message: &str,
        title: Option<&str>,
        project_id: Option<&str>,
    ) -> Result<RunSnapshot> {
        if message.trim().is_empty() {
            return Err(AppError::Validation(
                "Background action requires a nonempty message".into(),
            ));
        }
        if let Some(project) = project_id {
            return self
                .project_requests
                .enqueue_background(project, message, title)
                .await;
        }
        let title = title
            .filter(|value| !value.trim().is_empty())
            .map(title_from)
            .unwrap_or_else(|| title_from(message));
        let conversation = self
            .conversation
            .create_owned_conversation("local", "background", title)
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
