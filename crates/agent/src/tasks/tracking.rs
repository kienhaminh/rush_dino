//! Tracking items occupy the same Board row for their entire lifetime.
//! Only explicit activation can make a passive item claimable.
use super::*;

#[derive(
    Clone,
    Copy,
    Default,
    Debug,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    sqlx::Type,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
#[sqlx(rename_all = "snake_case")]
pub enum TaskMode {
    #[default]
    Execution,
    Tracking,
}

pub(crate) enum TrackingAction<'a> {
    Activate { bot: &'a str, run: &'a str },
    MarkDone,
}

impl TaskStore {
    pub(crate) async fn update_tracking(
        &self,
        origin: &TaskOrigin,
        task_id: &str,
        revision: i64,
        action: TrackingAction<'_>,
    ) -> Result<Task> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let task = fetch(&mut tx, task_id).await?;
        if !access::same_source(origin, &task.origin) {
            return Err(access::denied());
        }
        if task.mode != TaskMode::Tracking
            || task.status != TaskStatus::Todo
            || task.revision != revision
        {
            return Err(stale());
        }
        access::check_member(&mut tx, &task.origin, &task.origin.reply_bot_id).await?;
        match action {
            TrackingAction::MarkDone => {
                // The legacy table requires a non-null result for done rows.
                // task_state hides this sentinel from all result readers.
                sqlx::query(
                    "UPDATE tasks SET status='done',revision=revision+1,result='' WHERE task_id=?",
                )
                .bind(task_id)
                .execute(&mut *tx)
                .await?;
            }
            TrackingAction::Activate { bot, run } => {
                required(bot)?;
                access::check_member(&mut tx, &task.origin, bot).await?;
                let review = ReviewMode::for_assignment(&task.created_by, bot);
                let changed = sqlx::query(
                    "UPDATE tasks SET mode='execution',assignee_bot_id=?1,review_mode=?2,
                       revision=revision+1,admission_run_id=?3 WHERE task_id=?4 AND EXISTS(
                       SELECT 1 FROM runtime_runs WHERE id=?3 AND state NOT IN ('completed','failed','aborted') AND abort_requested=0)
                       AND NOT EXISTS(SELECT 1 FROM user_notifications WHERE id=?5)"
                ).bind(bot).bind(review).bind(run).bind(task_id)
                 .bind(crate::bot_messages::final_notification_id(run)).execute(&mut *tx).await?;
                if changed.rows_affected() != 1 {
                    return Err(stale());
                }
            }
        }
        let updated = fetch(&mut tx, task_id).await?;
        tx.commit().await?;
        Ok(updated)
    }
}
