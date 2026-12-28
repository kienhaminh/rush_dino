use super::*;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(rename_all = "snake_case")]
pub enum DeliveryStatus {
    Pending,
    Sending,
    Sent,
    Blocked,
    Unknown,
}

#[derive(Clone, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct TaskDelivery {
    pub delivery_id: String,
    pub task_id: String,
    #[sqlx(json)]
    pub origin: TaskOrigin,
    pub text: String,
    pub question_id: Option<String>,
}

pub(super) async fn enqueue(
    db: &mut SqliteConnection,
    task: &Task,
    question: Option<&str>,
    text: &str,
) -> Result<()> {
    sqlx::query("INSERT INTO task_deliveries(delivery_id,task_id,revision,question_id,text) VALUES(?,?,?,?,?)")
        .bind(id()).bind(&task.task_id).bind(task.revision).bind(question).bind(text).execute(db).await?;
    Ok(())
}

// Joining on the current question and revision prevents sending withdrawn
// questions after an answer, reassignment, edit or cancellation.
const ACTIVE: &str = "SELECT d.*,t.origin FROM task_deliveries d JOIN tasks t
    ON t.task_id=d.task_id AND t.revision=d.revision AND t.question_id IS d.question_id
    WHERE d.status='pending' AND t.status IN ('waiting','done')";

impl TaskStore {
    pub async fn pending_deliveries(&self) -> Result<Vec<TaskDelivery>> {
        Ok(sqlx::query_as(&format!("{ACTIVE} ORDER BY d.rowid"))
            .fetch_all(self.pool.as_ref())
            .await?)
    }
    pub async fn claim_delivery(&self, delivery_id: &str) -> Result<Option<TaskDelivery>> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let delivery: Option<TaskDelivery> =
            sqlx::query_as(&format!("{ACTIVE} AND d.delivery_id=?"))
                .bind(delivery_id)
                .fetch_optional(&mut *tx)
                .await?;
        if let Some(out) = &delivery {
            let task = fetch(&mut tx, &out.task_id).await?;
            if !access::member(&mut tx, &task.origin, &task.assignee_bot_id).await?
                || (out.question_id.is_none()
                    && artifacts::stale_outputs(&mut tx, &out.task_id).await?)
            {
                sqlx::query("UPDATE task_deliveries SET status='blocked' WHERE delivery_id=?")
                    .bind(delivery_id)
                    .execute(&mut *tx)
                    .await?;
                tx.commit().await?;
                return Ok(None);
            }
            sqlx::query("UPDATE task_deliveries SET status='sending' WHERE delivery_id=?")
                .bind(delivery_id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(delivery)
    }
    pub async fn finish_delivery(&self, delivery_id: &str, status: DeliveryStatus) -> Result<()> {
        if matches!(status, DeliveryStatus::Pending | DeliveryStatus::Sending) {
            return Err(AppError::Validation("Expected a delivery outcome".into()));
        }
        let changed = sqlx::query(
            "UPDATE task_deliveries SET status=? WHERE delivery_id=? AND status='sending'",
        )
        .bind(status)
        .bind(delivery_id)
        .execute(self.pool.as_ref())
        .await?;
        if changed.rows_affected() != 1 {
            return Err(stale());
        }
        Ok(())
    }
}
