//! A result page belongs to a completed direct child or declared input of the current assignment.
use super::{access, lifecycle, AppError, Result, TaskLease, TaskStore};
use serde_json::{json, Value};

const PAGE: usize = 3000;

impl TaskStore {
    pub(crate) async fn result_page(
        &self,
        lease: &TaskLease,
        id: &str,
        revision: i64,
        offset: i64,
    ) -> Result<Value> {
        let offset = usize::try_from(offset)
            .map_err(|_| AppError::Validation("Invalid result offset".into()))?;
        // Check membership and the live lease in the same snapshot as the page.
        let mut tx = self.pool.begin().await?;
        let parent = lifecycle::leased(&mut tx, lease).await?;
        access::ensure_group_member(&mut *tx, &parent.origin, &parent.assignee_bot_id).await?;
        let result: String = sqlx::query_scalar(
            "SELECT result FROM tasks
             WHERE task_id=?1 AND revision=?2 AND ((parent_task_id=?3 AND parent_revision=?4)
             OR EXISTS (SELECT 1 FROM task_dependencies d WHERE d.task_id=?3 AND d.revision=?4 AND d.input_id=?1))
             AND status='done' AND result IS NOT NULL",
        )
        .bind(id)
        .bind(revision)
        .bind(&parent.task_id)
        .bind(parent.revision)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(access::denied)?;
        tx.commit().await?;
        // SQLite length(TEXT) stops at NUL. Match the Unicode offsets used by the preview.
        let total = result.chars().count();
        if offset > total {
            return Err(AppError::Validation("Offset past result end".into()));
        }
        let text: String = result.chars().skip(offset).take(PAGE).collect();
        Ok(
            json!({"task_id":id,"revision":revision,"offset":offset,"result":text,
            "next_offset":(offset+PAGE<total).then_some(offset+PAGE),"total_chars":total}),
        )
    }
}
