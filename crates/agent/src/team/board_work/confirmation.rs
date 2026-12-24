//! A bot reports completion. Only its manager can accept that particular result.
use super::{required, BoardTurn};
use crate::{
    agent_message_store::{AgentMessageState, SendMessageOptions},
    bot_tasks::{BotTask, BotTaskStatus},
};
use rushdino_common::{AppError, Result};

impl BoardTurn<'_> {
    fn reviews(&self, task: &BotTask) -> bool {
        task.status == BotTaskStatus::Completed
            && task
                .assigned_agent
                .as_deref()
                .and_then(|bot| self.org.manager_of(bot))
                == Some(self.actor.as_str())
    }

    pub(crate) async fn review_token(&self, task: &BotTask) -> Result<Option<String>> {
        if !self.reviews(task) {
            return Ok(None);
        }
        Ok(sqlx::query_scalar(
            "SELECT c.review_token FROM bot_task_confirmations c JOIN bot_tasks t ON t.id=c.task_id
             WHERE t.id=? AND t.assigned_agent=? AND t.updated_at=? AND c.confirmed_at IS NULL",
        )
        .bind(&task.id)
        .bind(&task.assigned_agent)
        .bind(&task.updated_at)
        .fetch_optional(self.work.pool.as_ref())
        .await?)
    }

    pub(crate) async fn confirm(&self, id: Option<String>, token: Option<String>) -> Result<()> {
        let id = required(id, "id")?;
        let token = required(token, "review_token").map_err(|_| {
            AppError::Validation(
                "review_token is required: read the result with get, which returns it".into(),
            )
        })?;
        let task = self.visible_task(Some(id.clone())).await?;
        if !self.reviews(&task) {
            return Err(AppError::Validation(
                "Only the assignee’s direct manager can confirm a completed task.".into(),
            ));
        }
        let result = sqlx::query(
            "UPDATE bot_task_confirmations SET confirmed_by=?,confirmed_at=?
             WHERE task_id=? AND review_token=? AND confirmed_at IS NULL
               AND EXISTS (SELECT 1 FROM bot_tasks WHERE id=? AND status='completed' AND assigned_agent=?)",
        )
        .bind(&self.actor)
        .bind(chrono::Utc::now().to_rfc3339())
        .bind(&id)
        .bind(token)
        .bind(&id)
        .bind(task.assigned_agent)
        .execute(self.work.pool.as_ref())
        .await?;
        if result.rows_affected() == 0 {
            return Err(AppError::Conflict(
                "Task changed or was already confirmed. Check it again.".into(),
            ));
        }
        Ok(())
    }

    pub(super) async fn request_review(&self, previous: &BotTask, task: &BotTask) -> Result<()> {
        if previous.status == BotTaskStatus::Completed
            || task.status != BotTaskStatus::Completed
            || task.assigned_agent.as_deref() != Some(self.actor.as_str())
        {
            return Ok(());
        }
        let Some(manager) = self.org.manager_of(&self.actor) else {
            return Ok(());
        };
        // The lead closes a group's work and looks at every part there.
        if crate::groups::parts::is_part(&self.work.pool, &task.id).await? {
            return Ok(());
        }
        // The regular deliverable carries the request when the manager dispatched this turn.
        if let Some(message_id) = &task.last_message_id {
            if self.work.messages.get(message_id).await?.is_some_and(|m| {
                m.state == AgentMessageState::Processing
                    && m.from_agent == manager
                    && m.to_agent == self.actor
                    && m.reply_to_message_id.is_none()
            }) {
                return Ok(());
            }
        }
        self.work
            .messages
            .send_structured(SendMessageOptions {
                from: self.actor.clone(),
                to: manager.to_owned(),
                content: crate::team_board::review_request(&task.id),
                state: AgentMessageState::Pending,
                kind: Some("question".into()),
                ..Default::default()
            })
            .await?;
        Ok(())
    }
}
