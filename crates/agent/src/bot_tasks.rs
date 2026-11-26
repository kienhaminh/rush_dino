//! Durable Kanban task board (`bot_tasks`) for organizing and dispatching bot work.

use std::sync::Arc;

use chrono::{SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{sqlite::SqliteRow, QueryBuilder, Row, Sqlite, SqlitePool};
use uuid::Uuid;

use rushdino_common::{AppError, Result};

use crate::team_ops::normalize_agent_name;

const MAX_TITLE_CHARS: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BotTaskStatus {
    #[default]
    Backlog,
    InProgress,
    Review,
    Blocked,
    Done,
}

impl BotTaskStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Backlog => "backlog",
            Self::InProgress => "in_progress",
            Self::Review => "review",
            Self::Blocked => "blocked",
            Self::Done => "done",
        }
    }

    pub fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "backlog" => Ok(Self::Backlog),
            "in_progress" | "in-progress" => Ok(Self::InProgress),
            "review" => Ok(Self::Review),
            "blocked" => Ok(Self::Blocked),
            "done" => Ok(Self::Done),
            other => Err(AppError::Validation(format!("invalid task status: {other}"))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BotTaskPriority {
    Low,
    #[default]
    Medium,
    High,
    Urgent,
}

impl BotTaskPriority {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Urgent => "urgent",
        }
    }

    pub fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "low" => Ok(Self::Low),
            "medium" => Ok(Self::Medium),
            "high" => Ok(Self::High),
            "urgent" => Ok(Self::Urgent),
            other => Err(AppError::Validation(format!(
                "invalid task priority: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotTask {
    pub id: String,
    pub title: String,
    pub description: String,
    pub status: BotTaskStatus,
    pub priority: BotTaskPriority,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assigned_agent: Option<String>,
    pub position: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_message_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_proof: Option<String>,
    pub labels: Vec<String>,
    pub created_by: String,
    pub created_at: String,
    pub updated_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateBotTaskInput {
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub status: Option<String>,
    pub priority: Option<String>,
    pub assigned_agent: Option<String>,
    pub expected_proof: Option<String>,
    #[serde(default)]
    pub labels: Vec<String>,
    pub created_by: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateBotTaskInput {
    pub title: Option<String>,
    pub description: Option<String>,
    pub status: Option<String>,
    pub priority: Option<String>,
    pub assigned_agent: Option<String>,
    pub position: Option<i64>,
    pub expected_proof: Option<String>,
    pub labels: Option<Vec<String>>,
}

#[derive(Clone)]
pub struct BotTaskStore {
    pool: Arc<SqlitePool>,
}

impl BotTaskStore {
    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self { pool }
    }

    pub async fn list(
        &self,
        status: Option<BotTaskStatus>,
        agent: Option<&str>,
        query: Option<&str>,
    ) -> Result<Vec<BotTask>> {
        let mut qb = QueryBuilder::<Sqlite>::new(
            "SELECT id, title, description, status, priority, assigned_agent, position, \
             last_message_id, expected_proof, labels_json, created_by, created_at, updated_at, \
             completed_at FROM bot_tasks WHERE 1=1",
        );

        if let Some(status) = status {
            qb.push(" AND status = ").push_bind(status.as_str());
        }
        if let Some(agent) = agent.map(str::trim).filter(|s| !s.is_empty()) {
            if agent == "unassigned" {
                qb.push(" AND assigned_agent IS NULL");
            } else {
                qb.push(" AND assigned_agent = ")
                    .push_bind(normalize_agent_name(agent));
            }
        }
        if let Some(q) = query.map(str::trim).filter(|s| !s.is_empty()) {
            let pattern = format!("%{}%", q.to_ascii_lowercase());
            qb.push(" AND (LOWER(title) LIKE ")
                .push_bind(pattern.clone())
                .push(" OR LOWER(description) LIKE ")
                .push_bind(pattern)
                .push(")");
        }

        qb.push(" ORDER BY position ASC, updated_at DESC");
        let rows = qb.build().fetch_all(self.pool.as_ref()).await?;
        rows.into_iter().map(row_to_task).collect()
    }

    pub async fn get(&self, id: &str) -> Result<Option<BotTask>> {
        let row = sqlx::query(
            "SELECT id, title, description, status, priority, assigned_agent, position, \
             last_message_id, expected_proof, labels_json, created_by, created_at, updated_at, \
             completed_at FROM bot_tasks WHERE id = ?1",
        )
        .bind(id)
        .fetch_optional(self.pool.as_ref())
        .await?;
        row.map(row_to_task).transpose()
    }

    pub async fn create(&self, input: CreateBotTaskInput) -> Result<BotTask> {
        let title = normalize_title(&input.title)?;
        let description = input.description.trim().to_owned();
        let status = match input.status.as_deref() {
            Some(raw) => BotTaskStatus::parse(raw)?,
            None => BotTaskStatus::Backlog,
        };
        let priority = match input.priority.as_deref() {
            Some(raw) => BotTaskPriority::parse(raw)?,
            None => BotTaskPriority::Medium,
        };
        let assigned_agent = normalize_optional_agent(input.assigned_agent.as_deref());
        let expected_proof = normalize_optional_text(input.expected_proof.as_deref());
        let labels = normalize_labels(&input.labels);
        let labels_json =
            serde_json::to_string(&labels).map_err(|e| AppError::Agent(e.to_string()))?;
        let created_by = input
            .created_by
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("operator")
            .to_owned();

        let id = Uuid::new_v4().to_string();
        let now = now_rfc3339();
        let completed_at = (status == BotTaskStatus::Done).then(|| now.clone());

        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let next_pos: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(position), -1) + 1 FROM bot_tasks WHERE status = ?1",
        )
        .bind(status.as_str())
        .fetch_one(&mut *tx)
        .await?;

        sqlx::query(
            "INSERT INTO bot_tasks ( \
             id, title, description, status, priority, assigned_agent, position, \
             last_message_id, expected_proof, labels_json, created_by, created_at, updated_at, completed_at \
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, ?8, ?9, ?10, ?11, ?11, ?12)",
        )
        .bind(&id)
        .bind(&title)
        .bind(&description)
        .bind(status.as_str())
        .bind(priority.as_str())
        .bind(&assigned_agent)
        .bind(next_pos)
        .bind(&expected_proof)
        .bind(&labels_json)
        .bind(&created_by)
        .bind(&now)
        .bind(&completed_at)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;

        Ok(BotTask {
            id,
            title,
            description,
            status,
            priority,
            assigned_agent,
            position: next_pos,
            last_message_id: None,
            expected_proof,
            labels,
            created_by,
            created_at: now.clone(),
            updated_at: now,
            completed_at,
        })
    }

    pub async fn update(&self, id: &str, input: UpdateBotTaskInput) -> Result<BotTask> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query(
            "SELECT id, title, description, status, priority, assigned_agent, position, \
             last_message_id, expected_proof, labels_json, created_by, created_at, updated_at, \
             completed_at FROM bot_tasks WHERE id = ?1",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("unknown task: {id}")))?;
        let existing = row_to_task(row)?;

        let title = match input.title.as_deref() {
            Some(raw) => normalize_title(raw)?,
            None => existing.title,
        };
        let description = match input.description {
            Some(raw) => raw.trim().to_owned(),
            None => existing.description,
        };
        let next_status = match input.status.as_deref() {
            Some(raw) => BotTaskStatus::parse(raw)?,
            None => existing.status,
        };
        let priority = match input.priority.as_deref() {
            Some(raw) => BotTaskPriority::parse(raw)?,
            None => existing.priority,
        };
        let assigned_agent = match input.assigned_agent {
            Some(raw) => normalize_optional_agent(Some(&raw)),
            None => existing.assigned_agent,
        };
        let expected_proof = match input.expected_proof {
            Some(raw) => normalize_optional_text(Some(&raw)),
            None => existing.expected_proof,
        };
        let labels = match input.labels {
            Some(list) => normalize_labels(&list),
            None => existing.labels,
        };
        let position = match input.position {
            Some(pos) => pos.max(0),
            None if next_status != existing.status => sqlx::query_scalar(
                "SELECT COALESCE(MAX(position), -1) + 1 FROM bot_tasks WHERE status = ?1",
            )
            .bind(next_status.as_str())
            .fetch_one(&mut *tx)
            .await?,
            None => existing.position,
        };

        let now = now_rfc3339();
        let completed_at = if next_status == BotTaskStatus::Done {
            existing.completed_at.or_else(|| Some(now.clone()))
        } else {
            None
        };
        let labels_json =
            serde_json::to_string(&labels).map_err(|e| AppError::Agent(e.to_string()))?;

        sqlx::query(
            "UPDATE bot_tasks \
             SET title = ?2, description = ?3, status = ?4, priority = ?5, assigned_agent = ?6, \
                 position = ?7, expected_proof = ?8, labels_json = ?9, updated_at = ?10, \
                 completed_at = ?11 \
             WHERE id = ?1",
        )
        .bind(id)
        .bind(&title)
        .bind(&description)
        .bind(next_status.as_str())
        .bind(priority.as_str())
        .bind(&assigned_agent)
        .bind(position)
        .bind(&expected_proof)
        .bind(&labels_json)
        .bind(&now)
        .bind(&completed_at)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;

        Ok(BotTask {
            id: existing.id,
            title,
            description,
            status: next_status,
            priority,
            assigned_agent,
            position,
            last_message_id: existing.last_message_id,
            expected_proof,
            labels,
            created_by: existing.created_by,
            created_at: existing.created_at,
            updated_at: now,
            completed_at,
        })
    }

    pub async fn delete(&self, id: &str) -> Result<bool> {
        let res = sqlx::query("DELETE FROM bot_tasks WHERE id = ?1")
            .bind(id)
            .execute(self.pool.as_ref())
            .await?;
        Ok(res.rows_affected() > 0)
    }

    pub async fn mark_dispatched(
        &self,
        id: &str,
        agent_id: &str,
        message_id: &str,
    ) -> Result<BotTask> {
        let now = now_rfc3339();
        let normalized_agent = normalize_agent_name(agent_id);
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let existing = sqlx::query(
            "SELECT id, status FROM bot_tasks WHERE id = ?1",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("unknown task: {id}")))?;
        let current_status = BotTaskStatus::parse(existing.get::<&str, _>("status"))?;
        let next_pos: i64 = if current_status == BotTaskStatus::InProgress {
            sqlx::query_scalar("SELECT position FROM bot_tasks WHERE id = ?1")
                .bind(id)
                .fetch_one(&mut *tx)
                .await?
        } else {
            sqlx::query_scalar(
                "SELECT COALESCE(MAX(position), -1) + 1 FROM bot_tasks WHERE status = 'in_progress'",
            )
            .fetch_one(&mut *tx)
            .await?
        };

        sqlx::query(
            "UPDATE bot_tasks \
             SET assigned_agent = ?2, status = 'in_progress', position = ?3, \
                 last_message_id = ?4, updated_at = ?5, completed_at = NULL \
             WHERE id = ?1",
        )
        .bind(id)
        .bind(&normalized_agent)
        .bind(next_pos)
        .bind(message_id)
        .bind(&now)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;

        self.get(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("unknown task: {id}")))
    }

    /// Updates any in-progress board task linked to `message_id` after the bot run finishes.
    pub async fn sync_from_message(&self, message_id: &str, next_status: BotTaskStatus) -> Result<bool> {
        let now = now_rfc3339();
        let completed_at = (next_status == BotTaskStatus::Done).then(|| now.clone());
        let res = sqlx::query(
            "UPDATE bot_tasks \
             SET status = ?2, updated_at = ?3, completed_at = ?4 \
             WHERE last_message_id = ?1 AND status = 'in_progress'",
        )
        .bind(message_id)
        .bind(next_status.as_str())
        .bind(&now)
        .bind(&completed_at)
        .execute(self.pool.as_ref())
        .await?;
        Ok(res.rows_affected() > 0)
    }
}

fn now_rfc3339() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn normalize_title(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::Validation("task title is required".to_owned()));
    }
    if trimmed.chars().count() > MAX_TITLE_CHARS {
        return Err(AppError::Validation(format!(
            "task title must be at most {MAX_TITLE_CHARS} characters"
        )));
    }
    Ok(trimmed.to_owned())
}

fn normalize_optional_agent(raw: Option<&str>) -> Option<String> {
    raw.map(normalize_agent_name).filter(|s| !s.is_empty())
}

fn normalize_optional_text(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn normalize_labels(raw: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for item in raw {
        let label = item.trim();
        if !label.is_empty() && !out.iter().any(|existing: &String| existing.eq_ignore_ascii_case(label)) {
            out.push(label.to_owned());
        }
    }
    out
}

fn row_to_task(row: SqliteRow) -> Result<BotTask> {
    let status = BotTaskStatus::parse(row.get::<&str, _>("status"))?;
    let priority = BotTaskPriority::parse(row.get::<&str, _>("priority"))?;
    let labels_raw: String = row.get("labels_json");
    let labels: Vec<String> = serde_json::from_str(&labels_raw).unwrap_or_default();
    Ok(BotTask {
        id: row.get("id"),
        title: row.get("title"),
        description: row.get("description"),
        status,
        priority,
        assigned_agent: row.get("assigned_agent"),
        position: row.get("position"),
        last_message_id: row.get("last_message_id"),
        expected_proof: row.get("expected_proof"),
        labels,
        created_by: row.get("created_by"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
        completed_at: row.get("completed_at"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn setup_store() -> BotTaskStore {
        let dir = tempfile::tempdir().unwrap();
        let pool = Arc::new(
            rushdino_common::test_db::file_pool(&dir.path().join("data.db"))
                .await
                .unwrap(),
        );
        std::mem::forget(dir);
        BotTaskStore::new(pool)
    }

    #[tokio::test]
    async fn crud_dispatch_and_message_sync_lifecycle() {
        let store = setup_store().await;

        let err = store
            .create(CreateBotTaskInput {
                title: "   ".to_owned(),
                ..Default::default()
            })
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::Validation(_)));

        let created = store
            .create(CreateBotTaskInput {
                title: "Audit API error paths".to_owned(),
                description: "Check 4xx/5xx responses".to_owned(),
                priority: Some("high".to_owned()),
                assigned_agent: Some("Scout".to_owned()),
                labels: vec!["backend".to_owned(), "Backend".to_owned()],
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(created.status, BotTaskStatus::Backlog);
        assert_eq!(created.priority, BotTaskPriority::High);
        assert_eq!(created.assigned_agent.as_deref(), Some("scout"));
        assert_eq!(created.labels, vec!["backend"]);

        let dispatched = store
            .mark_dispatched(&created.id, "scout", "msg-123")
            .await
            .unwrap();
        assert_eq!(dispatched.status, BotTaskStatus::InProgress);
        assert_eq!(dispatched.last_message_id.as_deref(), Some("msg-123"));

        let synced = store
            .sync_from_message("msg-123", BotTaskStatus::Done)
            .await
            .unwrap();
        assert!(synced);

        let after = store.get(&created.id).await.unwrap().unwrap();
        assert_eq!(after.status, BotTaskStatus::Done);
        assert!(after.completed_at.is_some());

        // Clearing assignee with empty string and filtering works cleanly.
        let cleared = store
            .update(
                &created.id,
                UpdateBotTaskInput {
                    assigned_agent: Some(String::new()),
                    status: Some("backlog".to_owned()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(cleared.assigned_agent, None);
        assert_eq!(cleared.completed_at, None);

        let unassigned = store.list(None, Some("unassigned"), None).await.unwrap();
        assert_eq!(unassigned.len(), 1);

        assert!(store.delete(&created.id).await.unwrap());
        assert!(store.get(&created.id).await.unwrap().is_none());
    }
}
