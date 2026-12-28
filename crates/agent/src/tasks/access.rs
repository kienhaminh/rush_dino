//! Scope model access to the exact source conversation or executing task.
use super::*;
use crate::tool_contract::ToolContext;
use sqlx::{FromRow, Row};

pub(crate) fn denied() -> AppError {
    AppError::forbidden(
        "task_scope",
        "Use the original operator conversation and a current task or question.",
    )
}

pub(crate) fn same_source(a: &TaskOrigin, b: &TaskOrigin) -> bool {
    a.channel == b.channel
        && a.account_id == b.account_id
        && a.conversation_id == b.conversation_id
        && a.thread_id == b.thread_id
        && a.requester_id == b.requester_id
        && a.reply_bot_id == b.reply_bot_id
}

pub(crate) async fn external_origin(
    pool: &SqlitePool,
    c: &ToolContext,
    base: TaskOrigin,
) -> Result<TaskOrigin> {
    let receipt = c.channel_receipt_id.clone().or_else(|| {
        c.operator_messages
            .read()
            .ok()?
            .last()
            .map(|m| m.id.clone())
    });
    let row: Option<sqlx::types::Json<TaskOrigin>> =
        sqlx::query_scalar("SELECT origin FROM task_external_sources WHERE receipt_id=?")
            .bind(receipt)
            .fetch_optional(pool)
            .await?;
    row.map(|j| j.0)
        .filter(|o| {
            o.reply_bot_id == base.reply_bot_id
                && matches!(o.channel.as_str(), "channel" | "telegram_dm")
        })
        .ok_or_else(|| AppError::forbidden("task_source", "No verified external reply address"))
}

pub(crate) async fn ensure_member(pool: &SqlitePool, o: &TaskOrigin, bot: &str) -> Result<()> {
    if matches!(o.channel.as_str(), "channel" | "telegram_dm") && o.reply_bot_id != bot {
        return Err(denied());
    }
    ensure_group_member(pool, o, bot).await
}

pub(super) async fn ensure_group_member<'a>(
    db: impl sqlx::Executor<'a, Database = sqlx::Sqlite>,
    o: &TaskOrigin,
    bot: &str,
) -> Result<()> {
    if o.channel == "group"
        && !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM group_members WHERE group_id=? AND bot_id=?)",
        )
        .bind(&o.conversation_id)
        .bind(bot)
        .fetch_one(db)
        .await?
    {
        return Err(denied());
    }
    Ok(())
}

impl TaskStore {
    /// Read the worker and its direct assignments from the same snapshot as
    /// the lease check. A concurrent revision must not reveal new children.
    pub(crate) async fn worker_tasks(&self, lease: &TaskLease) -> Result<Vec<Task>> {
        let mut tx = self.pool.begin().await?;
        let worker = lifecycle::leased(&mut tx, lease).await?;
        if worker.coordinator_run_id.is_some() {
            return Err(denied());
        }
        ensure_group_member(&mut *tx, &worker.origin, &worker.assignee_bot_id).await?;
        let children: Vec<Task> = sqlx::query_as(
            "SELECT * FROM task_state WHERE parent_task_id=? AND parent_revision=?
             ORDER BY created_at,task_id",
        )
        .bind(&worker.task_id)
        .bind(worker.revision)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(std::iter::once(worker).chain(children).collect())
    }

    pub(crate) async fn visible_tasks(&self, origin: &TaskOrigin) -> Result<Vec<Task>> {
        let rows:Vec<Task>=sqlx::query_as("SELECT * FROM operator_task_state WHERE json_extract(origin,'$.conversationId')=? ORDER BY (status='waiting') DESC,created_at DESC")
          .bind(&origin.conversation_id).fetch_all(&*self.pool).await?;
        Ok(rows
            .into_iter()
            .filter(|t| same_source(origin, &t.origin))
            .take(50)
            .collect())
    }
    pub(crate) async fn current_lease(&self, c: &ToolContext) -> Result<TaskLease> {
        let run = c.run_id.as_deref().ok_or_else(denied)?;
        let row = sqlx::query(
            "SELECT * FROM task_state WHERE run_id=?1 AND assignee_bot_id=?2
             AND execution_conversation_id=?3 AND status='in_progress' AND lease_expires_at>unixepoch()
             AND NOT EXISTS (SELECT 1 FROM runtime_runs WHERE id=?1
                AND (abort_requested=1 OR state IN ('aborted','failed','completed')))",
        )
        .bind(run)
        .bind(c.actor())
        .bind(&c.conversation_id)
        .fetch_optional(self.pool.as_ref())
        .await?
        .ok_or_else(denied)?;
        Ok(TaskLease {
            task: Task::from_row(&row)?,
            lease_token: row.try_get("lease_token")?,
        })
    }
}
