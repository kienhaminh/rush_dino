//! Durable tasks. All timestamps use Unix seconds. Callers authorize origins
//! before admission and recheck the exact destination before any external IO.
use std::sync::Arc;

use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};
use sqlx::{types::Json, SqliteConnection, SqlitePool};
use uuid::Uuid;

pub(crate) mod access;
pub use access::current_address;
pub mod artifacts;
mod coordination;
mod dependencies;
mod recall;
pub(crate) use dependencies::TaskSpec;
pub(crate) use recall::SharedEvidence;

#[derive(sqlx::FromRow)]
pub(crate) struct TaskHandoff {
    pub agreement: Json<Vec<serde_json::Value>>,
    pub auto_delivery: bool,
    pub delivery_path: Option<String>,
    pub repair_draft: Option<String>,
    pub operator_message: Option<String>,
    pub draft: Option<String>,
}

mod delivery;
mod delivery_file;
pub use delivery_file::reserve_delivery;
mod document_path;
pub use document_path::{is_sensitive_path, valid_document};
mod lifecycle;
pub(crate) mod media;
#[cfg(feature = "test-support")]
pub use media::check_task_schema;
mod result_read;
mod review;
pub(crate) use review::ReviewLesson;
pub use review::{ReviewMode, TaskReview};
#[cfg(test)]
mod tests;
mod tracking;
mod tree;
pub use tracking::TaskMode;
pub(crate) use tracking::TrackingAction;

pub use delivery::{DeliveryStatus, TaskDelivery};

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TaskOrigin {
    pub channel: String,
    pub account_id: Option<String>,
    pub conversation_id: String,
    pub thread_id: Option<String>,
    pub source_message_id: String,
    pub requester_id: String,
    pub reply_bot_id: String,
}

impl TaskOrigin {
    fn source_key(&self) -> Result<String> {
        for value in [
            &self.channel,
            &self.conversation_id,
            &self.source_message_id,
            &self.requester_id,
            &self.reply_bot_id,
        ] {
            required(value)?;
        }
        // Channel receivers share one canonical inbound ID. Paired DM
        // conversation IDs already include the bot, account and chat.
        Ok(serde_json::json!([
            "root",
            self.channel,
            self.conversation_id,
            self.thread_id,
            self.source_message_id
        ])
        .to_string())
    }
}

#[derive(Clone)]
pub struct NewTask {
    pub origin: TaskOrigin,
    pub objective_key: String,
    pub goal: String,
    pub assignee_bot_id: String,
    pub space_id: Option<String>,
    pub due_at: Option<i64>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(rename_all = "snake_case")]
pub enum TaskStatus {
    Todo,
    InProgress,
    Waiting,
    InReview,
    Done,
    Cancelled,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskOutput {
    pub path: String,
    pub region: String,
    pub saved: String,
    pub current: Option<String>,
    pub space_id: Option<String>,
}

#[derive(Clone, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    #[serde(default)]
    pub mode: TaskMode,
    #[sqlx(default)]
    #[serde(default)]
    pub reviews: Json<Vec<TaskReview>>,
    #[serde(default)]
    pub review_mode: ReviewMode,
    pub reviewer_bot_id: Option<String>,
    #[sqlx(default)]
    #[serde(default)]
    pub outputs: Json<Vec<TaskOutput>>,
    pub task_id: String,
    #[sqlx(json)]
    pub origin: TaskOrigin,
    pub objective_key: String,
    pub created_by: String,
    pub created_at: i64,
    pub title: Option<String>,
    #[serde(default)]
    #[sqlx(json)]
    pub files: Vec<String>,
    pub goal: String,
    pub acceptance: Option<String>,
    #[serde(default)]
    #[sqlx(json)]
    pub depends_on: Vec<String>,
    #[serde(default)]
    #[sqlx(json)]
    pub reference_ids: Vec<String>,
    #[serde(default)]
    pub blocked: bool,
    pub assignee_bot_id: String,
    pub execution_conversation_id: String,
    pub revision: i64,
    pub status: TaskStatus,
    pub parent_task_id: Option<String>,
    pub space_id: Option<String>,
    pub due_at: Option<i64>,
    pub wake_at: Option<i64>,
    pub scheduled_waits: i64,
    pub waiting_reason: Option<String>,
    pub question_id: Option<String>,
    pub answer: Option<String>,
    pub result: Option<String>,
    pub delivery_status: Option<DeliveryStatus>,
    pub run_id: Option<String>,
    #[serde(skip)]
    pub(crate) coordinator_run_id: Option<String>,
}

#[derive(Clone)]
pub struct TaskLease {
    pub task: Task,
    pub lease_token: String,
}

#[derive(Clone)]
pub struct TaskStore {
    pool: Arc<SqlitePool>,
}

fn id() -> String {
    Uuid::new_v4().to_string()
}

fn required(value: &str) -> Result<()> {
    if value.trim().is_empty() {
        return Err(AppError::Validation("Task fields cannot be blank".into()));
    }
    Ok(())
}

fn stale() -> AppError {
    AppError::Conflict("Task state or lease changed".into())
}

async fn fetch(db: &mut SqliteConnection, task_id: &str) -> Result<Task> {
    sqlx::query_as("SELECT * FROM task_state WHERE task_id=?")
        .bind(task_id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| AppError::NotFound("Task".into()))
}

impl TaskStore {
    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self { pool }
    }

    pub async fn create_task(&self, input: NewTask) -> Result<Task> {
        self.create_task_with_files(input, media::Files::default(), None)
            .await
    }

    pub(crate) async fn create_task_with_files<'a>(
        &self,
        input: NewTask,
        files: media::Files<'_>,
        spec: impl Into<TaskSpec<'a>>,
    ) -> Result<Task> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let task = insert(&mut tx, &input, None, files, spec.into()).await?;
        tx.commit().await?;
        Ok(task)
    }

    pub async fn get(&self, task_id: &str) -> Result<Option<Task>> {
        Ok(sqlx::query_as("SELECT * FROM task_state WHERE task_id=?")
            .bind(task_id)
            .fetch_optional(self.pool.as_ref())
            .await?)
    }

    pub async fn list(&self) -> Result<Vec<Task>> {
        Ok(
            sqlx::query_as("SELECT * FROM operator_task_state ORDER BY created_at DESC, task_id")
                .fetch_all(self.pool.as_ref())
                .await?,
        )
    }

    /// The operator can review submissions even when the Kanban view is hidden.
    pub async fn attention(&self, detail: Option<&str>) -> Result<Vec<Task>> {
        self.operator_tasks(detail, true).await
    }

    pub async fn board(&self, detail: Option<&str>) -> Result<Vec<Task>> {
        self.operator_tasks(detail, false).await
    }

    async fn operator_tasks(
        &self,
        detail: Option<&str>,
        attention_only: bool,
    ) -> Result<Vec<Task>> {
        Ok(sqlx::query_as(
            "SELECT task_id, mode, origin, objective_key, created_by, created_at, title, files, goal,
                    assignee_bot_id, execution_conversation_id, revision, status, parent_task_id,
                    space_id, due_at, wake_at, scheduled_waits, acceptance, depends_on, reference_ids, blocked, waiting_reason, question_id, answer,
                    CASE WHEN task_id=?1 THEN result END AS result,
                    review_mode, reviewer_bot_id, CASE WHEN task_id=?1 THEN reviews ELSE '[]' END AS reviews,
                    delivery_status, run_id, coordinator_run_id,
                    (SELECT json_group_array(json_object(
                       'path',r.path,'region',r.region,'saved',r.modified_at,
                       'current',e.modified_at,'spaceId',e.space_id))
                     FROM task_artifact_results r
                     LEFT JOIN task_artifact_access a USING(task_id,revision,path,region,local_id)
                     LEFT JOIN space_local_grants g ON g.token_hash=a.grant_hash
                     LEFT JOIN space_local_entries e ON e.space_id=g.space_id AND e.path=r.path
                        AND e.local_id=r.local_id AND e.active=1
                     WHERE r.task_id=t.task_id AND r.revision=t.revision) AS outputs
             FROM operator_task_state t
             WHERE NOT ?2 OR (status='waiting' AND question_id IS NOT NULL
                   AND json_extract(origin, '$.channel')='desktop')
                OR (status='in_review' AND review_mode='user')
             ORDER BY created_at DESC, task_id",
        )
        .bind(detail)
        .bind(attention_only)
        .fetch_all(self.pool.as_ref())
        .await?)
    }

    pub async fn ready(&self) -> Result<Vec<Task>> {
        self.release_coordinators().await?;
        Ok(sqlx::query_as(
            "SELECT * FROM runnable_tasks
                ORDER BY row_number() OVER (PARTITION BY origin ORDER BY created_at,task_id),
                         created_at,task_id",
        )
        .fetch_all(self.pool.as_ref())
        .await?)
    }
}

fn fallback_title(goal: &str) -> String {
    for line in goal.lines().map(str::trim) {
        if line == "Attached:" {
            return "Attachment".to_owned();
        }
        if line.starts_with("```") {
            continue;
        }
        let mut title = line.split_whitespace().collect::<Vec<_>>().join(" ");
        title.retain(|c| !c.is_control());
        if title.trim().is_empty() {
            continue;
        }
        if let Some((end, _)) = title.char_indices().nth(100) {
            title.truncate(end);
            title.pop();
            title.truncate(title.trim_end().len());
            title.push('…');
        }
        return title;
    }
    "Task".to_owned()
}

async fn insert(
    db: &mut SqliteConnection,
    input: &NewTask,
    parent: Option<&Task>,
    files: media::Files<'_>,
    spec: TaskSpec<'_>,
) -> Result<Task> {
    if spec.mode == TaskMode::Tracking
        && (parent.is_some()
            || input.assignee_bot_id != input.origin.reply_bot_id
            || !files.paths.is_empty()
            || !spec.artifacts.is_empty()
            || !spec.reference_ids.is_empty()
            || !spec.depends_on.is_empty()
            || spec.delivery.is_some())
    {
        return Err(AppError::Validation(
            "Tracked tasks cannot delegate work or grant access.".into(),
        ));
    }
    required(&input.objective_key)?;
    required(&input.goal)?;
    required(&input.assignee_bot_id)?;
    access::check_member(db, &input.origin, &input.assignee_bot_id).await?;
    let title = spec.title.map(str::trim).filter(|s| !s.is_empty());
    let stored_title = title
        .map(str::to_owned)
        .unwrap_or_else(|| fallback_title(&input.goal));
    // Direct assignments keep the operator's admission key even when a
    // coordinator owns the join. A retry cannot move the same objective
    // from a peer to self (or vice versa) and accidentally execute it twice.
    let (key, creator) = match parent {
        Some(p) if p.coordinator_run_id.is_none() => (
            format!("child:{}:{}", p.task_id, p.revision),
            &p.assignee_bot_id,
        ),
        _ => (input.origin.source_key()?, &input.origin.reply_bot_id),
    };
    let mode = match spec.review_mode.unwrap_or_default() {
        _ if parent.is_some() && creator == &input.assignee_bot_id => ReviewMode::Auto,
        ReviewMode::Bot if creator == &input.assignee_bot_id => ReviewMode::User,
        mode => mode,
    };
    let created = sqlx::query("INSERT INTO tasks(task_id,source_key,objective_key,origin,created_by,assignee_bot_id,
        execution_conversation_id,goal,space_id,due_at,parent_task_id,parent_revision,depth,files,title,acceptance,review_mode,mode)
        VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,coalesce((SELECT depth+1 FROM tasks WHERE task_id=?11),0),?13,?14,?15,?16,?17)
        ON CONFLICT(source_key,objective_key) DO NOTHING")
        .bind(id()).bind(&key).bind(&input.objective_key).bind(Json(&input.origin)).bind(creator)
        .bind(&input.assignee_bot_id).bind(id()).bind(&input.goal).bind(&input.space_id).bind(input.due_at)
        .bind(parent.map(|p| &p.task_id)).bind(parent.map(|p| p.revision)).bind(Json(files.paths)).bind(&stored_title).bind(spec.acceptance).bind(mode).bind(spec.mode).execute(&mut *db).await?;
    let task: Task =
        sqlx::query_as("SELECT * FROM task_state WHERE source_key=? AND objective_key=?")
            .bind(key)
            .bind(&input.objective_key)
            .fetch_one(&mut *db)
            .await?;
    if task.mode != spec.mode
        || task.origin != input.origin
        || task.review_mode != mode
        || task.parent_task_id.as_ref() != parent.map(|p| &p.task_id)
        || task.goal != input.goal
        || task.acceptance.as_deref() != spec.acceptance
        || task.files != files.paths
        // Older assignments can have a NULL title on replay.
        || task.title.as_ref().map_or(title.is_some(), |saved| saved != &stored_title)
        || task.space_id != input.space_id
        || task.due_at != input.due_at
        || task.assignee_bot_id != input.assignee_bot_id
    {
        return Err(AppError::Conflict(
            "Task objective already admitted with different inputs".into(),
        ));
    }
    if created.rows_affected() == 1 {
        if !files.paths.is_empty() {
            media::bind(db, &task, files).await?;
        }
        return dependencies::configure(db, &task, spec, files).await;
    }
    // A worker may have added waits for children since admission. Those
    // children cannot have existed when its caller supplied the initial DAG.
    let initial: Vec<String> = sqlx::query_scalar(
        "SELECT d.input_id FROM task_dependencies d JOIN tasks i ON i.task_id=d.input_id
         WHERE d.task_id=?1 AND d.revision=?2 AND d.required=1 AND i.parent_task_id IS NOT ?1",
    )
    .bind(&task.task_id)
    .bind(task.revision)
    .fetch_all(&mut *db)
    .await?;
    let edits: Vec<String> = sqlx::query_scalar(
        "SELECT path || CASE WHEN region='' THEN '' ELSE '#' || region END
         FROM task_artifact_access WHERE task_id=? AND revision=?",
    )
    .bind(&task.task_id)
    .bind(task.revision)
    .fetch_all(db)
    .await?;
    for (saved, requested) in [
        (&initial, spec.depends_on),
        (&task.reference_ids, spec.reference_ids),
        (&edits, spec.artifacts),
    ] {
        if saved.len() != requested.len() || saved.iter().any(|id| !requested.contains(id)) {
            return Err(stale());
        }
    }
    Ok(task)
}
