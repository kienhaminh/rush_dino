//! SQLite store for shared team tasks with atomic claiming, dependency gating, and priority ordering.
use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use rushdino_common::{AppError, Result, db};
use sqlx::{QueryBuilder, Row, Sqlite, SqlitePool, sqlite::SqliteRow};
use uuid::Uuid;

use super::types::{NewTask, Task, TaskQuery, TaskStatus, TaskUpdate};
use crate::constants::{TASK_DEFAULT_LIMIT, TASK_MAX_LIMIT};

const SELECT_COLS: &str = "id, title, scope, acceptance_criteria, tags, depends_on, resources, \
    priority, status, created_by, assigned_to, session_id, trace_id, result, error, created_at, \
    claimed_at, completed_at, updated_at";

/// Persistent SQLite task queue shared across all peer bots and HTTP routes.
#[derive(Clone)]
pub struct TaskStore {
    pool: SqlitePool,
}

impl TaskStore {
    pub async fn connect(url: &str) -> Result<Self> {
        let pool = db::open_pool(url).await?;
        Self::from_pool(pool).await
    }

    pub async fn from_pool(pool: SqlitePool) -> Result<Self> {
        db::run_migrations(&pool).await?;
        Ok(Self { pool })
    }

    /// Creates a new `open` task with validated title and scope.
    pub async fn create(&self, new: NewTask) -> Result<Task> {
        let title = new.title.trim();
        if title.is_empty() {
            return Err(AppError::Validation("task title must not be empty".into()));
        }
        let scope = new.scope.trim();
        if scope.is_empty() {
            return Err(AppError::Validation("task scope must not be empty".into()));
        }
        let created_by = new.created_by.trim();
        if created_by.is_empty() {
            return Err(AppError::Validation("created_by must not be empty".into()));
        }
        let acceptance = new.acceptance_criteria.trim();
        let tags = normalize_tags(new.tags);
        let tags_json = serde_json::to_string(&tags).unwrap_or_else(|_| "[]".to_owned());
        let depends_on = normalize_list(new.depends_on);
        self.validate_dependencies(None, &depends_on).await?;
        let depends_json = serde_json::to_string(&depends_on).unwrap_or_else(|_| "[]".to_owned());
        let resources = normalize_list(new.resources);
        let resources_json = serde_json::to_string(&resources).unwrap_or_else(|_| "[]".to_owned());
        let assigned_to = new
            .assigned_to
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        let id = Uuid::new_v4().to_string();
        let now = Utc::now();
        let now_s = now.to_rfc3339();

        sqlx::query(
            "INSERT INTO tasks
             (id, title, scope, acceptance_criteria, tags, depends_on, resources, priority,
              status, created_by, assigned_to, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'open', ?9, ?10, ?11, ?11)",
        )
        .bind(&id)
        .bind(title)
        .bind(scope)
        .bind(acceptance)
        .bind(&tags_json)
        .bind(&depends_json)
        .bind(&resources_json)
        .bind(new.priority.as_str())
        .bind(created_by)
        .bind(&assigned_to)
        .bind(&now_s)
        .execute(&self.pool)
        .await?;

        Ok(Task {
            id,
            title: title.to_owned(),
            scope: scope.to_owned(),
            acceptance_criteria: acceptance.to_owned(),
            tags,
            depends_on,
            resources,
            priority: new.priority,
            status: TaskStatus::Open,
            created_by: created_by.to_owned(),
            assigned_to,
            session_id: None,
            trace_id: None,
            result: None,
            error: None,
            created_at: now,
            claimed_at: None,
            completed_at: None,
            updated_at: now,
        })
    }

    pub async fn get(&self, id: &str) -> Result<Option<Task>> {
        let sql = format!("SELECT {SELECT_COLS} FROM tasks WHERE id = ?1");
        let row = sqlx::query(&sql)
            .bind(id.trim())
            .fetch_optional(&self.pool)
            .await?;
        row.map(row_to_task).transpose()
    }

    /// Lists tasks filtered by optional status, assignee, and creator, newest updated first.
    pub async fn list(&self, query: TaskQuery) -> Result<Vec<Task>> {
        let limit = query
            .limit
            .unwrap_or(TASK_DEFAULT_LIMIT)
            .clamp(1, TASK_MAX_LIMIT) as i64;
        let mut qb: QueryBuilder<'_, Sqlite> =
            QueryBuilder::new(format!("SELECT {SELECT_COLS} FROM tasks WHERE 1=1"));
        if let Some(status) = query.status {
            qb.push(" AND status = ").push_bind(status.as_str());
        }
        if let Some(assigned) = query
            .assigned_to
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            qb.push(" AND assigned_to = ").push_bind(assigned);
        }
        if let Some(creator) = query
            .created_by
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            qb.push(" AND created_by = ").push_bind(creator);
        }
        qb.push(" ORDER BY updated_at DESC, created_at DESC LIMIT ")
            .push_bind(limit);

        let rows = qb.build().fetch_all(&self.pool).await?;
        rows.into_iter().map(row_to_task).collect()
    }

    /// Returns all `open` tasks ordered by priority (`high` > `normal` > `low`), then oldest first.
    pub async fn open_tasks(&self) -> Result<Vec<Task>> {
        let sql = format!(
            "SELECT {SELECT_COLS} FROM tasks
             WHERE status = 'open'
             ORDER BY
               CASE priority WHEN 'high' THEN 0 WHEN 'normal' THEN 1 ELSE 2 END ASC,
               created_at ASC"
        );
        let rows = sqlx::query(&sql).fetch_all(&self.pool).await?;
        rows.into_iter().map(row_to_task).collect()
    }

    /// Returns `open` tasks whose `depends_on` prerequisites are all `done`.
    pub async fn ready_open_tasks(&self) -> Result<Vec<Task>> {
        let open = self.open_tasks().await?;
        let mut ready = Vec::with_capacity(open.len());
        for task in open {
            if self.dependencies_done(&task.depends_on).await? {
                ready.push(task);
            }
        }
        Ok(ready)
    }

    /// Loads completed prerequisite tasks listed in `task.depends_on` in order.
    pub async fn completed_dependencies(&self, task: &Task) -> Result<Vec<Task>> {
        let mut out = Vec::new();
        for dep_id in &task.depends_on {
            if let Some(dep) = self.get(dep_id).await?
                && dep.status == TaskStatus::Done
            {
                out.push(dep);
            }
        }
        Ok(out)
    }

    /// Updates mutable fields on a task (re-opening `blocked` tasks if reassigned).
    pub async fn update(&self, id: &str, patch: TaskUpdate) -> Result<Task> {
        let mut current = self
            .get(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("task '{id}' not found")))?;
        if matches!(current.status, TaskStatus::Done | TaskStatus::Cancelled) {
            return Err(AppError::Validation(format!(
                "cannot update task '{}' in '{}' state",
                current.id, current.status
            )));
        }
        if let Some(title) = patch.title {
            let trimmed = title.trim();
            if trimmed.is_empty() {
                return Err(AppError::Validation("task title must not be empty".into()));
            }
            current.title = trimmed.to_owned();
        }
        if let Some(scope) = patch.scope {
            let trimmed = scope.trim();
            if trimmed.is_empty() {
                return Err(AppError::Validation("task scope must not be empty".into()));
            }
            current.scope = trimmed.to_owned();
        }
        if let Some(criteria) = patch.acceptance_criteria {
            current.acceptance_criteria = criteria.trim().to_owned();
        }
        if let Some(tags) = patch.tags {
            current.tags = normalize_tags(tags);
        }
        if let Some(depends_on) = patch.depends_on {
            let normalized = normalize_list(depends_on);
            self.validate_dependencies(Some(&current.id), &normalized)
                .await?;
            current.depends_on = normalized;
        }
        if let Some(resources) = patch.resources {
            current.resources = normalize_list(resources);
        }
        if let Some(priority) = patch.priority {
            current.priority = priority;
        }
        if let Some(assigned_opt) = patch.assigned_to {
            current.assigned_to = assigned_opt
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            if current.status == TaskStatus::Blocked {
                current.status = TaskStatus::Open;
                current.error = None;
            }
        }

        let now = Utc::now();
        let tags_json = serde_json::to_string(&current.tags).unwrap_or_else(|_| "[]".to_owned());
        let depends_json =
            serde_json::to_string(&current.depends_on).unwrap_or_else(|_| "[]".to_owned());
        let resources_json =
            serde_json::to_string(&current.resources).unwrap_or_else(|_| "[]".to_owned());
        sqlx::query(
            "UPDATE tasks
             SET title = ?1, scope = ?2, acceptance_criteria = ?3, tags = ?4, depends_on = ?5,
                 resources = ?6, priority = ?7, assigned_to = ?8, status = ?9, error = ?10,
                 updated_at = ?11
             WHERE id = ?12",
        )
        .bind(&current.title)
        .bind(&current.scope)
        .bind(&current.acceptance_criteria)
        .bind(&tags_json)
        .bind(&depends_json)
        .bind(&resources_json)
        .bind(current.priority.as_str())
        .bind(&current.assigned_to)
        .bind(current.status.as_str())
        .bind(&current.error)
        .bind(now.to_rfc3339())
        .bind(&current.id)
        .execute(&self.pool)
        .await?;

        current.updated_at = now;
        Ok(current)
    }

    /// Atomically transitions an `open` task to `in_progress` for `bot_id`.
    /// Returns `Ok(None)` if another peer already claimed it or it is assigned to someone else.
    pub async fn claim(&self, id: &str, bot_id: &str, session_id: &str) -> Result<Option<Task>> {
        let now = Utc::now().to_rfc3339();
        let res = sqlx::query(
            "UPDATE tasks
             SET status = 'in_progress',
                 assigned_to = ?2,
                 session_id = ?3,
                 claimed_at = ?4,
                 error = NULL,
                 updated_at = ?4
             WHERE id = ?1
               AND status = 'open'
               AND (assigned_to IS NULL OR assigned_to = ?2)",
        )
        .bind(id.trim())
        .bind(bot_id.trim())
        .bind(session_id.trim())
        .bind(&now)
        .execute(&self.pool)
        .await?;

        if res.rows_affected() == 0 {
            return Ok(None);
        }
        self.get(id).await
    }

    /// Attaches the execution `trace_id` to an active task.
    pub async fn set_trace(&self, id: &str, trace_id: &str) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        sqlx::query("UPDATE tasks SET trace_id = ?1, updated_at = ?2 WHERE id = ?3")
            .bind(trace_id)
            .bind(&now)
            .bind(id.trim())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Marks an `in_progress` task as `done` with its factual `result`.
    pub async fn complete(&self, id: &str, bot_id: &str, result: &str) -> Result<Task> {
        let current = self
            .get(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("task '{id}' not found")))?;
        if current.status != TaskStatus::InProgress {
            return Err(AppError::Validation(format!(
                "task '{}' is '{}' (expected 'in_progress')",
                current.id, current.status
            )));
        }
        if current.assigned_to.as_deref() != Some(bot_id.trim()) {
            return Err(AppError::Validation(format!(
                "task '{}' is assigned to '{}' rather than '{bot_id}'",
                current.id,
                current.assigned_to.as_deref().unwrap_or("nobody")
            )));
        }
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "UPDATE tasks
             SET status = 'done', result = ?1, error = NULL, completed_at = ?2, updated_at = ?2
             WHERE id = ?3",
        )
        .bind(result.trim())
        .bind(&now)
        .bind(&current.id)
        .execute(&self.pool)
        .await?;

        self.get(&current.id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("task '{}' not found", current.id)))
    }

    /// Marks an `in_progress` task as `blocked` with a clear `reason`.
    pub async fn block(&self, id: &str, bot_id: &str, reason: &str) -> Result<Task> {
        let current = self
            .get(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("task '{id}' not found")))?;
        if current.status != TaskStatus::InProgress {
            return Err(AppError::Validation(format!(
                "task '{}' is '{}' (expected 'in_progress')",
                current.id, current.status
            )));
        }
        if current.assigned_to.as_deref() != Some(bot_id.trim()) {
            return Err(AppError::Validation(format!(
                "task '{}' is assigned to '{}' rather than '{bot_id}'",
                current.id,
                current.assigned_to.as_deref().unwrap_or("nobody")
            )));
        }
        let reason = reason.trim();
        if reason.is_empty() {
            return Err(AppError::Validation(
                "block reason must not be empty".into(),
            ));
        }
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "UPDATE tasks
             SET status = 'blocked', error = ?1, updated_at = ?2
             WHERE id = ?3",
        )
        .bind(reason)
        .bind(&now)
        .bind(&current.id)
        .execute(&self.pool)
        .await?;

        self.get(&current.id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("task '{}' not found", current.id)))
    }

    /// Cancels an unfinished task (`open`, `in_progress`, or `blocked`).
    pub async fn cancel(&self, id: &str) -> Result<Task> {
        let current = self
            .get(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("task '{id}' not found")))?;
        if current.status == TaskStatus::Done {
            return Err(AppError::Validation(format!(
                "cannot cancel completed task '{}'",
                current.id
            )));
        }
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "UPDATE tasks
             SET status = 'cancelled', completed_at = ?1, updated_at = ?1
             WHERE id = ?2",
        )
        .bind(&now)
        .bind(&current.id)
        .execute(&self.pool)
        .await?;

        self.get(&current.id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("task '{}' not found", current.id)))
    }

    pub async fn delete(&self, id: &str) -> Result<()> {
        let res = sqlx::query("DELETE FROM tasks WHERE id = ?1")
            .bind(id.trim())
            .execute(&self.pool)
            .await?;
        if res.rows_affected() == 0 {
            return Err(AppError::NotFound(format!("task '{id}' not found")));
        }
        Ok(())
    }

    /// Resets orphaned `in_progress` tasks back to `open` after an unclean server restart.
    pub async fn reset_stale_in_progress(&self) -> Result<usize> {
        let now = Utc::now().to_rfc3339();
        let res = sqlx::query(
            "UPDATE tasks
             SET status = 'open', claimed_at = NULL, updated_at = ?1
             WHERE status = 'in_progress'",
        )
        .bind(&now)
        .execute(&self.pool)
        .await?;
        Ok(usize::try_from(res.rows_affected()).unwrap_or(0))
    }
    async fn dependencies_done(&self, deps: &[String]) -> Result<bool> {
        for dep_id in deps {
            let status: Option<String> =
                sqlx::query_scalar("SELECT status FROM tasks WHERE id = ?1")
                    .bind(dep_id)
                    .fetch_optional(&self.pool)
                    .await?;
            if status.as_deref() != Some("done") {
                return Ok(false);
            }
        }
        Ok(true)
    }

    async fn validate_dependencies(
        &self,
        self_id: Option<&str>,
        depends_on: &[String],
    ) -> Result<()> {
        if depends_on.is_empty() {
            return Ok(());
        }
        if let Some(id) = self_id
            && depends_on.iter().any(|d| d == id)
        {
            return Err(AppError::Validation(format!(
                "task '{id}' cannot depend on itself"
            )));
        }
        for dep_id in depends_on {
            let exists: Option<String> = sqlx::query_scalar("SELECT id FROM tasks WHERE id = ?1")
                .bind(dep_id)
                .fetch_optional(&self.pool)
                .await?;
            if exists.is_none() {
                return Err(AppError::Validation(format!(
                    "dependency task '{dep_id}' not found"
                )));
            }
        }
        let Some(target_id) = self_id else {
            return Ok(());
        };
        // Reject cycles: walk transitive dependencies of `depends_on` to ensure none reach `target_id`.
        let rows = sqlx::query("SELECT id, depends_on FROM tasks")
            .fetch_all(&self.pool)
            .await?;
        let mut graph: HashMap<String, Vec<String>> = HashMap::with_capacity(rows.len());
        for row in rows {
            let id: String = row.try_get("id")?;
            let raw: String = row.try_get("depends_on")?;
            graph.insert(id, serde_json::from_str(&raw).unwrap_or_default());
        }
        let mut stack: Vec<String> = depends_on.to_vec();
        let mut visited: HashSet<String> = HashSet::new();
        while let Some(node) = stack.pop() {
            if node == target_id {
                return Err(AppError::Validation(format!(
                    "cyclic task dependency involving '{target_id}'"
                )));
            }
            if visited.insert(node.clone())
                && let Some(nexts) = graph.get(&node)
            {
                stack.extend(nexts.iter().cloned());
            }
        }
        Ok(())
    }
}

fn normalize_tags(tags: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for raw in tags {
        let tag = raw.trim().to_ascii_lowercase();
        if !tag.is_empty() && !out.contains(&tag) {
            out.push(tag);
        }
    }
    out
}

fn normalize_list(items: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for raw in items {
        let trimmed = raw.trim().to_owned();
        if !trimmed.is_empty() && !out.contains(&trimmed) {
            out.push(trimmed);
        }
    }
    out
}

fn parse_ts(raw: &str) -> Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|e| AppError::Agent(format!("invalid task timestamp '{raw}': {e}")))
}

fn row_to_task(row: SqliteRow) -> Result<Task> {
    let tags_raw: String = row.try_get("tags")?;
    let depends_raw: String = row.try_get("depends_on")?;
    let resources_raw: String = row.try_get("resources")?;
    let priority_raw: String = row.try_get("priority")?;
    let status_raw: String = row.try_get("status")?;
    let created_raw: String = row.try_get("created_at")?;
    let claimed_raw: Option<String> = row.try_get("claimed_at")?;
    let completed_raw: Option<String> = row.try_get("completed_at")?;
    let updated_raw: String = row.try_get("updated_at")?;

    Ok(Task {
        id: row.try_get("id")?,
        title: row.try_get("title")?,
        scope: row.try_get("scope")?,
        acceptance_criteria: row.try_get("acceptance_criteria")?,
        tags: serde_json::from_str(&tags_raw).unwrap_or_default(),
        depends_on: serde_json::from_str(&depends_raw).unwrap_or_default(),
        resources: serde_json::from_str(&resources_raw).unwrap_or_default(),
        priority: priority_raw.parse()?,
        status: status_raw.parse()?,
        created_by: row.try_get("created_by")?,
        assigned_to: row.try_get("assigned_to")?,
        session_id: row.try_get("session_id")?,
        trace_id: row.try_get("trace_id")?,
        result: row.try_get("result")?,
        error: row.try_get("error")?,
        created_at: parse_ts(&created_raw)?,
        claimed_at: claimed_raw.as_deref().map(parse_ts).transpose()?,
        completed_at: completed_raw.as_deref().map(parse_ts).transpose()?,
        updated_at: parse_ts(&updated_raw)?,
    })
}
