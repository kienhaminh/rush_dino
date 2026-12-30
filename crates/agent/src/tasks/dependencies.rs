//! Dependency edges belong to the consuming revision. All mutations run under
//! BEGIN IMMEDIATE, including the path check and the final readiness decision.
use super::*;

#[derive(Clone, Copy, Default)]
pub(crate) struct TaskSpec<'a> {
    pub mode: TaskMode,
    pub review_mode: Option<ReviewMode>,
    pub delivery: Option<&'a str>,
    pub title: Option<&'a str>,
    pub depends_on: &'a [String],
    pub reference_ids: &'a [String],
    pub acceptance: Option<&'a str>,
    pub artifacts: &'a [String],
}

impl<'a> From<Option<&'a str>> for TaskSpec<'a> {
    fn from(title: Option<&'a str>) -> Self {
        Self {
            title,
            ..Self::default()
        }
    }
}

pub(super) async fn link(
    db: &mut SqliteConnection,
    task: &Task,
    input: &str,
    mandatory: bool,
) -> Result<bool> {
    let producer = fetch(db, input).await.map_err(|err| match err {
        AppError::NotFound(_) => access::denied(),
        _ => err,
    })?;
    if producer.mode == TaskMode::Tracking
        || task.origin != producer.origin
        || task.space_id != producer.space_id
    {
        return Err(access::denied());
    }
    let cycle: bool = sqlx::query_scalar(
        "WITH RECURSIVE upstream(id) AS (
            VALUES(?1) UNION SELECT d.input_id FROM upstream u
            JOIN tasks t ON t.task_id=u.id
            JOIN task_dependencies d ON d.task_id=t.task_id AND d.revision=t.revision)
         SELECT EXISTS(SELECT 1 FROM upstream WHERE id=?2)",
    )
    .bind(input)
    .bind(&task.task_id)
    .fetch_one(&mut *db)
    .await?;
    if cycle {
        return Err(AppError::Validation("Circular task dependency".into()));
    }
    let added = sqlx::query(
        "INSERT INTO task_dependencies(task_id,revision,input_id,required) VALUES(?,?,?,?)
         ON CONFLICT(task_id,revision,input_id) DO UPDATE SET required=1
         WHERE required=0 AND excluded.required=1",
    )
    .bind(&task.task_id)
    .bind(task.revision)
    .bind(input)
    .bind(mandatory)
    .execute(db)
    .await?;
    Ok(added.rows_affected() != 0)
}

pub(super) async fn configure(
    db: &mut SqliteConnection,
    task: &Task,
    spec: TaskSpec<'_>,
    files: media::Files<'_>,
) -> Result<Task> {
    artifacts::bind(db, task, spec.artifacts, files).await?;
    if spec.depends_on.len() + spec.reference_ids.len() > 32 {
        return Err(AppError::Validation("Choose at most 32 inputs".into()));
    }
    for (ids, mandatory) in [(spec.depends_on, true), (spec.reference_ids, false)] {
        for input in ids {
            if !link(db, task, input, mandatory).await? {
                return Err(AppError::Validation("Duplicate task input".into()));
            }
        }
    }
    if !spec.depends_on.is_empty() {
        sqlx::query("UPDATE tasks SET status='waiting',waiting_inputs=1 WHERE task_id=?")
            .bind(&task.task_id)
            .execute(&mut *db)
            .await?;
        refresh(db, Some(&task.task_id), None).await?;
    }
    fetch(db, &task.task_id).await
}

/// Recheck a newly waiting consumer or only the consumers of a changed
/// producer. Recovery also reconciles lost notifications with both IDs NULL.
pub(super) async fn refresh(
    db: &mut SqliteConnection,
    consumer: Option<&str>,
    producer: Option<&str>,
) -> Result<()> {
    sqlx::query(
        "WITH pending AS (
           SELECT t.task_id, t.coordinator_run_id IS NULL AND count(u.input_id)=0 AS ready,
                  max(u.failed) AS failed
           FROM tasks t LEFT JOIN task_unmet u ON u.task_id=t.task_id AND u.revision=t.revision
           WHERE t.status='waiting' AND t.waiting_inputs=1
             AND (?1 IS NULL OR t.task_id=?1)
             AND (?2 IS NULL OR EXISTS (SELECT 1 FROM task_dependencies d
               WHERE d.task_id=t.task_id AND d.revision=t.revision AND d.input_id=?2 AND d.required=1))
           GROUP BY t.task_id)
         UPDATE tasks SET status=CASE WHEN p.ready THEN 'todo' ELSE 'waiting' END,
            waiting_inputs=NOT p.ready,waiting_reason=CASE
              WHEN p.failed THEN 'A required task was cancelled or has no output. Revise the scope or cancel this task.'
              WHEN NOT p.ready THEN 'Waiting for required tasks' END
         FROM pending p WHERE tasks.task_id=p.task_id"
    ).bind(consumer).bind(producer).execute(db).await?;
    Ok(())
}

impl TaskStore {
    pub(crate) async fn inputs(&self, task: &Task) -> Result<Vec<Task>> {
        Ok(sqlx::query_as(
            "SELECT t.* FROM task_dependencies d JOIN task_state t ON t.task_id=d.input_id
             WHERE d.task_id=? AND d.revision=? ORDER BY t.created_at,t.task_id",
        )
        .bind(&task.task_id)
        .bind(task.revision)
        .fetch_all(self.pool.as_ref())
        .await?)
    }
}
