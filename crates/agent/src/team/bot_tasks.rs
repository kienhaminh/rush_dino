//! Durable Kanban task board (`bot_tasks`) for organizing and dispatching bot work.

use std::{collections::HashMap, sync::Arc};

use chrono::{SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{sqlite::SqliteRow, QueryBuilder, Row, Sqlite, SqlitePool};
use uuid::Uuid;

use rushdino_common::{AppError, Result};

use crate::team_ops::normalize_agent_name;

#[path = "retention.rs"]
pub mod retention;

const MAX_TITLE_CHARS: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BotTaskStatus {
    #[default]
    #[serde(alias = "backlog")]
    Todo,
    #[serde(alias = "blocked", alias = "review", alias = "in-progress")]
    InProgress,
    NeedsYou,
    #[serde(alias = "done")]
    Completed,
}

impl BotTaskStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Todo => "todo",
            Self::InProgress => "in_progress",
            Self::NeedsYou => "needs_you",
            Self::Completed => "completed",
        }
    }

    pub fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "todo" | "backlog" => Ok(Self::Todo),
            "in_progress" | "in-progress" | "review" | "blocked" => Ok(Self::InProgress),
            "needs_you" => Ok(Self::NeedsYou),
            "completed" | "done" => Ok(Self::Completed),
            other => Err(AppError::Validation(format!(
                "invalid task status: {other}"
            ))),
        }
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default, schemars::JsonSchema,
)]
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived_at: Option<String>,
    #[serde(default)]
    pub keep: bool,
    /// The task this one was split from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    /// Work areas (modules, folders, topics) used to spot overlapping work between bots.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub areas: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize, schemars::JsonSchema)]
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
    /// The task this one was split from.
    pub parent_id: Option<String>,
    /// Work areas such as `desktop/chat` or a folder path.
    #[serde(default)]
    pub areas: Vec<String>,
    /// The channel whose turn creates the task; set from the turn's context, never from a request
    /// (docs/features/channels.md#review).
    #[serde(skip)]
    #[schemars(skip)]
    pub origin_channel_id: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, schemars::JsonSchema)]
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
    pub areas: Option<Vec<String>>,
}

/// What a bot hands in when it closes a card.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Report<'a> {
    pub summary: Option<&'a str>,
    /// What it checked in the result, and what came out.
    pub checked: Option<&'a str>,
    pub evidence: &'a [String],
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
             completed_at, archived_at, keep, parent_id, areas_json FROM bot_tasks WHERE 1=1",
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
             completed_at, archived_at, keep, parent_id, areas_json FROM bot_tasks WHERE id = ?1",
        )
        .bind(id)
        .fetch_optional(self.pool.as_ref())
        .await?;
        row.map(row_to_task).transpose()
    }

    pub async fn is_group_task(&self, id: &str) -> Result<bool> {
        let is_group: bool =
            sqlx::query_scalar("SELECT origin_group_id IS NOT NULL FROM bot_tasks WHERE id = ?1")
                .bind(id)
                .fetch_optional(self.pool.as_ref())
                .await?
                .unwrap_or(false);
        Ok(is_group)
    }

    pub async fn create(&self, input: CreateBotTaskInput) -> Result<BotTask> {
        self.create_in_group(input, None).await
    }

    pub async fn create_in_group(
        &self,
        input: CreateBotTaskInput,
        group: Option<&str>,
    ) -> Result<BotTask> {
        let title = normalize_title(&input.title)?;
        let description = input.description.trim().to_owned();
        let status = match input.status.as_deref() {
            Some(raw) => BotTaskStatus::parse(raw)?,
            None => BotTaskStatus::Todo,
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
        let areas = normalize_areas(&input.areas);
        let areas_json =
            serde_json::to_string(&areas).map_err(|e| AppError::Agent(e.to_string()))?;
        let parent_id = normalize_optional_text(input.parent_id.as_deref());
        let created_by = input
            .created_by
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("operator")
            .to_owned();

        let id = Uuid::new_v4().to_string();
        let now = now_rfc3339();
        let completed_at = (status == BotTaskStatus::Completed).then(|| now.clone());

        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if let Some(group) = group {
            crate::group_work::check_task_members(
                &mut tx,
                group,
                &created_by,
                assigned_agent.as_deref(),
            )
            .await?;
        }
        let next_pos: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(position), -1) + 1 FROM bot_tasks WHERE status = ?1",
        )
        .bind(status.as_str())
        .fetch_one(&mut *tx)
        .await?;

        sqlx::query(
            "INSERT INTO bot_tasks ( \
             id, title, description, status, priority, assigned_agent, position, \
             last_message_id, expected_proof, labels_json, created_by, created_at, updated_at, completed_at, \
             origin_channel_id, parent_id, areas_json, origin_group_id \
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, ?8, ?9, ?10, ?11, ?11, ?12, \
             (SELECT id FROM channels WHERE id = ?13), (SELECT id FROM bot_tasks WHERE id = ?14), ?15, ?16)",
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
        .bind(input.origin_channel_id.as_deref())
        .bind(parent_id.as_deref())
        .bind(&areas_json)
        .bind(group)
        .execute(&mut *tx)
        .await?;

        let task = BotTask {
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
            archived_at: None,
            keep: false,
            parent_id,
            areas,
        };
        let extractor = rushdino_context::AnchorExtractor::default();
        rushdino_context::sync_bot_task_in(
            &mut tx,
            &task_to_graph_record(
                &task,
                group.map(str::to_owned),
                input.origin_channel_id.clone(),
            ),
            &extractor,
        )
        .await?;
        tx.commit().await?;

        Ok(task)
    }

    pub async fn update(&self, id: &str, input: UpdateBotTaskInput) -> Result<BotTask> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let updated = Self::update_in(&mut tx, id, input).await?;
        tx.commit().await?;
        Ok(updated)
    }

    pub(crate) async fn complete(
        &self,
        id: &str,
        author: &str,
        report: Report<'_>,
    ) -> Result<BotTask> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let updated = Self::complete_in(&mut tx, id, author, report).await?;
        tx.commit().await?;
        Ok(updated)
    }

    pub(crate) async fn complete_in(
        tx: &mut sqlx::SqliteConnection,
        id: &str,
        author: &str,
        report: Report<'_>,
    ) -> Result<BotTask> {
        let said = |text: Option<&str>, field: &str| {
            let text = text.map(str::trim).filter(|s| !s.is_empty());
            if text.is_some_and(|s| s.chars().count() > MAX_NOTE_CHARS) {
                return Err(AppError::Validation(format!(
                    "{field} must be at most {MAX_NOTE_CHARS} characters"
                )));
            }
            Ok(text.map(str::to_owned))
        };
        let summary = said(report.summary, "note")?;
        let checked = said(report.checked, "checked")?;
        let updated = Self::update_in(
            tx,
            id,
            UpdateBotTaskInput {
                status: Some("completed".into()),
                ..Default::default()
            },
        )
        .await?;
        crate::task_evidence::record_in(tx, id, summary.as_deref(), report.evidence).await?;
        crate::task_evidence::record_checked_in(tx, id, checked.as_deref()).await?;
        let checked = checked.map(|text| format!("Checked: {text}"));
        let note: Vec<String> = summary.into_iter().chain(checked).collect();
        if !note.is_empty() {
            let body = note.join("\n\n");
            let note_id = Uuid::new_v4().to_string();
            sqlx::query(
                "INSERT INTO bot_task_notes(id,task_id,author,body,created_at) VALUES(?,?,?,?,?)",
            )
            .bind(&note_id)
            .bind(id)
            .bind(author)
            .bind(&body)
            .bind(&updated.updated_at)
            .execute(&mut *tx)
            .await?;
            let extractor = rushdino_context::AnchorExtractor::default();
            rushdino_context::sync_task_note_in(
                tx,
                &rushdino_context::TaskNoteGraphRecord {
                    id: note_id,
                    task_id: id.to_owned(),
                    author: author.to_owned(),
                    body,
                    kind: if author == "system" {
                        "system_event"
                    } else {
                        "comment"
                    }
                    .to_owned(),
                    reply_to_note_id: None,
                    created_at: updated.updated_at.clone(),
                },
                &extractor,
            )
            .await?;
        }
        Ok(updated)
    }

    pub(crate) async fn update_in(
        tx: &mut sqlx::SqliteConnection,
        id: &str,
        input: UpdateBotTaskInput,
    ) -> Result<BotTask> {
        let row = sqlx::query(
            "SELECT id, title, description, status, priority, assigned_agent, position, \
             last_message_id, expected_proof, labels_json, created_by, created_at, updated_at, \
             completed_at, archived_at, keep, parent_id, areas_json, origin_group_id, origin_channel_id FROM bot_tasks WHERE id = ?1",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("unknown task: {id}")))?;
        let group: Option<String> = row.try_get("origin_group_id")?;
        let origin_channel: Option<String> = row.try_get("origin_channel_id")?;
        let existing = row_to_task(row)?;
        if let (Some(group), Some(assigned)) = (
            group.as_deref(),
            normalize_optional_agent(input.assigned_agent.as_deref()),
        ) {
            if existing.assigned_agent.as_deref() != Some(assigned.as_str()) {
                crate::group_work::check_task_members(tx, group, "operator", Some(&assigned))
                    .await?;
            }
        }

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
        let areas = match input.areas {
            Some(list) => normalize_areas(&list),
            None => existing.areas,
        };
        let areas_json =
            serde_json::to_string(&areas).map_err(|e| AppError::Agent(e.to_string()))?;
        let position = match input.position {
            Some(pos) => pos.max(0),
            None if next_status != existing.status => {
                sqlx::query_scalar(
                    "SELECT COALESCE(MAX(position), -1) + 1 FROM bot_tasks WHERE status = ?1",
                )
                .bind(next_status.as_str())
                .fetch_one(&mut *tx)
                .await?
            }
            None => existing.position,
        };

        let now = now_rfc3339();
        let completed_at = if next_status == BotTaskStatus::Completed {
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
                 completed_at = ?11, areas_json = ?12, \
                 check_asked_at = CASE WHEN ?4 = 'completed' THEN NULL ELSE check_asked_at END \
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
        .bind(&areas_json)
        .execute(&mut *tx)
        .await?;

        let updated = BotTask {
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
            archived_at: existing
                .archived_at
                .filter(|_| next_status == BotTaskStatus::Completed),
            keep: existing.keep,
            parent_id: existing.parent_id,
            areas,
        };
        let extractor = rushdino_context::AnchorExtractor::default();
        rushdino_context::sync_bot_task_in(
            tx,
            &task_to_graph_record(&updated, group, origin_channel),
            &extractor,
        )
        .await?;
        Ok(updated)
    }

    pub async fn delete(&self, id: &str) -> Result<bool> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let res = sqlx::query("DELETE FROM bot_tasks WHERE id = ?1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        if res.rows_affected() > 0 {
            rushdino_context::delete_node_in(&mut tx, &rushdino_context::task_node_id(id)).await?;
        }
        tx.commit().await?;
        Ok(res.rows_affected() > 0)
    }

    pub async fn delete_completed(&self, id: &str) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let deleted = sqlx::query("DELETE FROM bot_tasks WHERE id = ?1 AND status = 'completed'")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        if deleted.rows_affected() == 0 {
            let status: Option<String> =
                sqlx::query_scalar("SELECT status FROM bot_tasks WHERE id = ?1")
                    .bind(id)
                    .fetch_optional(&mut *tx)
                    .await?;
            return Err(match status {
                Some(status) => AppError::Conflict(format!(
                    "Task is now {status}. Only tasks in Done can be deleted this way."
                )),
                None => AppError::NotFound(format!("unknown task: {id}")),
            });
        }
        rushdino_context::delete_node_in(&mut tx, &rushdino_context::task_node_id(id)).await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn mark_dispatched(
        &self,
        id: &str,
        agent_id: &str,
        message_id: &str,
    ) -> Result<BotTask> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        Self::mark_dispatched_in(&mut tx, id, agent_id, message_id).await?;
        tx.commit().await?;

        self.get(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("unknown task: {id}")))
    }

    pub(crate) async fn mark_dispatched_in(
        conn: &mut sqlx::SqliteConnection,
        id: &str,
        agent_id: &str,
        message_id: &str,
    ) -> Result<()> {
        let now = now_rfc3339();
        let normalized_agent = normalize_agent_name(agent_id);
        let existing =
            sqlx::query("SELECT id, status, origin_group_id FROM bot_tasks WHERE id = ?1")
                .bind(id)
                .fetch_optional(&mut *conn)
                .await?
                .ok_or_else(|| AppError::NotFound(format!("unknown task: {id}")))?;
        if let Some(group) = existing.try_get::<Option<String>, _>("origin_group_id")? {
            crate::group_work::check_task_members(
                conn,
                &group,
                "operator",
                Some(&normalized_agent),
            )
            .await?;
        }
        let current_status = BotTaskStatus::parse(existing.get::<&str, _>("status"))?;
        let next_pos: i64 = if current_status == BotTaskStatus::InProgress {
            sqlx::query_scalar("SELECT position FROM bot_tasks WHERE id = ?1")
                .bind(id)
                .fetch_one(&mut *conn)
                .await?
        } else {
            sqlx::query_scalar(
                "SELECT COALESCE(MAX(position), -1) + 1 FROM bot_tasks WHERE status = 'in_progress'",
            )
            .fetch_one(&mut *conn)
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
        .execute(&mut *conn)
        .await?;
        if let Some(row) = sqlx::query(
            "SELECT id, title, description, status, priority, assigned_agent, position, \
             last_message_id, expected_proof, labels_json, created_by, created_at, updated_at, \
             completed_at, archived_at, keep, parent_id, areas_json, origin_group_id, origin_channel_id \
             FROM bot_tasks WHERE id = ?1",
        )
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?
        {
            let grp: Option<String> = row.try_get("origin_group_id")?;
            let ch: Option<String> = row.try_get("origin_channel_id")?;
            let task = row_to_task(row)?;
            let extractor = rushdino_context::AnchorExtractor::default();
            rushdino_context::sync_bot_task_in(
                conn,
                &task_to_graph_record(&task, grp, ch),
                &extractor,
            )
            .await?;
        }
        Ok(())
    }

    /// Updates any in-progress board task linked to `message_id` after the bot run finishes.
    pub async fn sync_from_message(
        &self,
        message_id: &str,
        next_status: BotTaskStatus,
    ) -> Result<bool> {
        let mut conn = self.pool.acquire().await?;
        Self::sync_from_message_in(&mut conn, message_id, next_status).await
    }

    pub(crate) async fn sync_from_message_in(
        conn: &mut sqlx::SqliteConnection,
        message_id: &str,
        next_status: BotTaskStatus,
    ) -> Result<bool> {
        let now = now_rfc3339();
        let completed_at = (next_status == BotTaskStatus::Completed).then(|| now.clone());
        let res = sqlx::query(
            "UPDATE bot_tasks \
             SET status = ?2, updated_at = ?3, completed_at = ?4 \
             WHERE last_message_id = ?1 AND status = 'in_progress'",
        )
        .bind(message_id)
        .bind(next_status.as_str())
        .bind(&now)
        .bind(&completed_at)
        .execute(conn)
        .await?;
        Ok(res.rows_affected() > 0)
    }
}

fn default_note_kind() -> String {
    "comment".to_owned()
}

/// A note or comment left on a task; delivered to the assignee at its next turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotTaskNote {
    pub id: String,
    pub task_id: String,
    pub author: String,
    pub body: String,
    pub created_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seen_at: Option<String>,
    #[serde(default = "default_note_kind")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to_note_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mentions: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct TaskCommentSummary {
    pub comment_count: usize,
    pub needs_operator_reply: bool,
    pub latest_operator_mention: Option<BotTaskNote>,
}

/// How the task behind a finished inbox turn ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnTaskOutcome {
    /// The bot marked it done itself.
    Done(BotTask),
    /// The bot paused the task or registered a wait.
    Stopped(BotTask),
    /// The bot left it in progress without registering a wait.
    Unmarked(BotTask),
}

const MAX_NOTE_CHARS: usize = 2000;
const TASK_COLUMNS: &str = "id, title, description, status, priority, assigned_agent, position, \
     last_message_id, expected_proof, labels_json, created_by, created_at, updated_at, \
     completed_at, archived_at, keep, parent_id, areas_json";

impl BotTaskStore {
    /// The task a dispatched inbox message carries, if any.
    pub async fn by_message(&self, message_id: &str) -> Result<Option<BotTask>> {
        let row = sqlx::query(&format!(
            "SELECT {TASK_COLUMNS} FROM bot_tasks WHERE last_message_id = ?1 \
             ORDER BY updated_at DESC LIMIT 1"
        ))
        .bind(message_id)
        .fetch_optional(self.pool.as_ref())
        .await?;
        row.map(row_to_task).transpose()
    }

    /// Tasks on the boards of `agents` that are not done, plus done ones finished after `done_since`.
    pub async fn board_for(
        &self,
        agents: &[String],
        done_since: Option<&str>,
    ) -> Result<Vec<BotTask>> {
        if agents.is_empty() {
            return Ok(Vec::new());
        }
        let mut qb = QueryBuilder::<Sqlite>::new(format!(
            "SELECT {TASK_COLUMNS} FROM bot_tasks WHERE assigned_agent IN ("
        ));
        let mut sep = qb.separated(", ");
        for agent in agents {
            sep.push_bind(agent.clone());
        }
        qb.push(") AND (status <> 'completed'");
        if let Some(since) = done_since {
            qb.push(" OR completed_at >= ").push_bind(since.to_owned());
        }
        qb.push(") ORDER BY assigned_agent, ")
            .push(PRIORITY_ORDER)
            .push(", position ASC");
        let rows = qb.build().fetch_all(self.pool.as_ref()).await?;
        rows.into_iter().map(row_to_task).collect()
    }

    /// Every task someone is holding right now (in progress or awaiting operator input).
    pub async fn active(&self) -> Result<Vec<BotTask>> {
        let rows = sqlx::query(&format!(
            "SELECT {TASK_COLUMNS} FROM bot_tasks \
             WHERE status IN ('in_progress', 'needs_you') AND assigned_agent IS NOT NULL \
             ORDER BY assigned_agent, updated_at DESC"
        ))
        .fetch_all(self.pool.as_ref())
        .await?;
        rows.into_iter().map(row_to_task).collect()
    }

    /// The next backlog task on `agent`'s own board: most urgent first, then board order. A part
    /// of a group's work is left to its group, which starts it.
    pub async fn next_backlog_for(&self, agent: &str) -> Result<Option<BotTask>> {
        let row = sqlx::query(&format!(
            "SELECT {TASK_COLUMNS} FROM bot_tasks \
             WHERE assigned_agent = ?1 AND status = 'todo' \
               AND id NOT IN (SELECT task_id FROM group_parts) \
             ORDER BY {PRIORITY_ORDER}, position ASC, created_at ASC LIMIT 1"
        ))
        .bind(normalize_agent_name(agent))
        .fetch_optional(self.pool.as_ref())
        .await?;
        row.map(row_to_task).transpose()
    }

    /// How many tasks `agent` is working on right now.
    pub async fn in_progress_count(&self, agent: &str) -> Result<i64> {
        Ok(sqlx::query_scalar(
            "SELECT COUNT(*) FROM bot_tasks WHERE assigned_agent = ?1 AND status = 'in_progress'",
        )
        .bind(normalize_agent_name(agent))
        .fetch_one(self.pool.as_ref())
        .await?)
    }

    pub(crate) async fn has_active_wait(&self, id: &str) -> Result<bool> {
        Ok(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM task_waits WHERE task_id=? AND state IN ('waiting','overdue'))")
            .bind(id).fetch_one(self.pool.as_ref()).await?)
    }

    /// Settles the task behind a finished inbox turn. The bot is expected to have marked it
    /// itself. A registered wait owns the next turn.
    pub async fn finish_turn(&self, message_id: &str) -> Result<Option<TurnTaskOutcome>> {
        let Some(task) = self.by_message(message_id).await? else {
            return Ok(None);
        };
        Ok(Some(match task.status {
            BotTaskStatus::Completed => TurnTaskOutcome::Done(task),
            BotTaskStatus::InProgress => {
                if self.has_active_wait(&task.id).await? {
                    return Ok(Some(TurnTaskOutcome::Stopped(task)));
                }
                self.add_note(
                    &task.id,
                    "system",
                    "The bot finished its turn without marking this task, so it remains in progress.",
                )
                .await?;
                TurnTaskOutcome::Unmarked(task)
            }
            _ => TurnTaskOutcome::Stopped(task),
        }))
    }

    pub async fn add_note(&self, task_id: &str, author: &str, body: &str) -> Result<BotTaskNote> {
        let kind = if author == "system" {
            "system_event"
        } else {
            "comment"
        };
        self.add_note_detailed(task_id, author, body, kind, None, Vec::new())
            .await
    }

    pub async fn add_note_detailed(
        &self,
        task_id: &str,
        author: &str,
        body: &str,
        kind: &str,
        reply_to_note_id: Option<&str>,
        mentions: Vec<String>,
    ) -> Result<BotTaskNote> {
        let body = body.trim();
        if body.is_empty() {
            return Err(AppError::Validation("note is required".to_owned()));
        }
        if body.chars().count() > MAX_NOTE_CHARS {
            return Err(AppError::Validation(format!(
                "note must be at most {MAX_NOTE_CHARS} characters"
            )));
        }
        let kind = match kind {
            "system_event" => "system_event",
            _ => "comment",
        };
        if let Some(parent_id) = reply_to_note_id {
            let exists: Option<String> = sqlx::query_scalar(
                "SELECT id FROM bot_task_notes WHERE id = ?1 AND task_id = ?2 LIMIT 1",
            )
            .bind(parent_id)
            .bind(task_id)
            .fetch_optional(self.pool.as_ref())
            .await?;
            if exists.is_none() {
                return Err(AppError::Validation(format!(
                    "unknown parent comment: {parent_id}"
                )));
            }
        }
        let mentions_json = if mentions.is_empty() {
            None
        } else {
            Some(serde_json::to_string(&mentions).map_err(|e| AppError::Agent(e.to_string()))?)
        };
        let note = BotTaskNote {
            id: Uuid::new_v4().to_string(),
            task_id: task_id.to_owned(),
            author: author.to_owned(),
            body: body.to_owned(),
            created_at: now_rfc3339(),
            seen_at: None,
            kind: kind.to_owned(),
            reply_to_note_id: reply_to_note_id.map(str::to_owned),
            mentions,
        };
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let res = sqlx::query(
            "INSERT INTO bot_task_notes (id, task_id, author, body, created_at, kind, reply_to_note_id, mentions_json) \
             SELECT ?1, id, ?3, ?4, ?5, ?6, ?7, ?8 FROM bot_tasks WHERE id = ?2",
        )
        .bind(&note.id)
        .bind(task_id)
        .bind(&note.author)
        .bind(&note.body)
        .bind(&note.created_at)
        .bind(&note.kind)
        .bind(&note.reply_to_note_id)
        .bind(&mentions_json)
        .execute(&mut *tx)
        .await?;
        if res.rows_affected() == 0 {
            return Err(AppError::NotFound(format!("unknown task: {task_id}")));
        }
        let extractor = rushdino_context::AnchorExtractor::default();
        rushdino_context::sync_task_note_in(
            &mut tx,
            &rushdino_context::TaskNoteGraphRecord {
                id: note.id.clone(),
                task_id: note.task_id.clone(),
                author: note.author.clone(),
                body: note.body.clone(),
                kind: note.kind.clone(),
                reply_to_note_id: note.reply_to_note_id.clone(),
                created_at: note.created_at.clone(),
            },
            &extractor,
        )
        .await?;
        tx.commit().await?;
        Ok(note)
    }

    pub async fn get_note(&self, task_id: &str, note_id: &str) -> Result<Option<BotTaskNote>> {
        let row = sqlx::query(
            "SELECT id, task_id, author, body, created_at, seen_at, kind, reply_to_note_id, mentions_json \
             FROM bot_task_notes WHERE id = ?1 AND task_id = ?2 LIMIT 1",
        )
        .bind(note_id)
        .bind(task_id)
        .fetch_optional(self.pool.as_ref())
        .await?;
        Ok(row.map(row_to_note))
    }

    pub async fn notes(&self, task_id: &str) -> Result<Vec<BotTaskNote>> {
        let rows = sqlx::query(
            "SELECT id, task_id, author, body, created_at, seen_at, kind, reply_to_note_id, mentions_json \
             FROM bot_task_notes WHERE task_id = ?1 ORDER BY created_at ASC, rowid ASC",
        )
        .bind(task_id)
        .fetch_all(self.pool.as_ref())
        .await?;
        Ok(rows.into_iter().map(row_to_note).collect())
    }

    pub async fn comment_summaries(&self) -> Result<HashMap<String, TaskCommentSummary>> {
        self.comment_summaries_for(None).await
    }

    pub async fn comment_summaries_for(
        &self,
        task_id: Option<&str>,
    ) -> Result<HashMap<String, TaskCommentSummary>> {
        let mut query = QueryBuilder::<Sqlite>::new(
            "SELECT id, task_id, author, body, created_at, seen_at, kind, reply_to_note_id, mentions_json \
             FROM bot_task_notes WHERE kind = 'comment'",
        );
        if let Some(id) = task_id {
            query.push(" AND task_id = ").push_bind(id);
        }
        query.push(" ORDER BY created_at ASC, rowid ASC");
        let rows = query.build().fetch_all(self.pool.as_ref()).await?;
        let mut out: HashMap<String, TaskCommentSummary> = HashMap::new();
        for row in rows {
            let note = row_to_note(row);
            let entry = out.entry(note.task_id.clone()).or_default();
            entry.comment_count += 1;
            if note.author == "operator" || note.author == "user" {
                entry.needs_operator_reply = false;
                entry.latest_operator_mention = None;
            } else if note.mentions.iter().any(|m| m == "operator") {
                entry.needs_operator_reply = true;
                entry.latest_operator_mention = Some(note);
            }
        }
        Ok(out)
    }

    /// Mark only the notes delivered alongside this board assignment.
    pub async fn take_unseen_notes(&self, agent: &str, task: &str) -> Result<Vec<BotTaskNote>> {
        let agent = normalize_agent_name(agent);
        let rows = sqlx::query(
            "SELECT n.id, n.task_id, n.author, n.body, n.created_at, n.seen_at, n.kind, n.reply_to_note_id, n.mentions_json \
             FROM bot_task_notes n JOIN bot_tasks t ON t.id = n.task_id \
             WHERE t.assigned_agent = ?1 AND n.seen_at IS NULL AND n.author <> ?1 AND t.id = ?2 \
             ORDER BY n.created_at ASC LIMIT 20",
        )
        .bind(&agent)
        .bind(task)
        .fetch_all(self.pool.as_ref())
        .await?;
        let out: Vec<_> = rows.into_iter().map(row_to_note).collect();
        if !out.is_empty() {
            let now = now_rfc3339();
            let mut qb = QueryBuilder::<Sqlite>::new("UPDATE bot_task_notes SET seen_at = ");
            qb.push_bind(now).push(" WHERE id IN (");
            let mut sep = qb.separated(", ");
            for note in &out {
                sep.push_bind(note.id.clone());
            }
            qb.push(")");
            qb.build().execute(self.pool.as_ref()).await?;
        }
        Ok(out)
    }

    /// Whether a comment on the task names `bot`, which asks it to read the task and answer there.
    pub async fn is_named_on(&self, id: &str, bot: &str) -> Result<bool> {
        Ok(sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM bot_task_notes n, json_each(n.mentions_json) named \
             WHERE n.task_id=? AND named.value=?)",
        )
        .bind(id)
        .bind(bot)
        .fetch_one(self.pool.as_ref())
        .await?)
    }

    /// Active tasks held by other bots that look like the same work as `task`: a shared work
    /// area (one area containing the other), or most of the title's words in common.
    pub async fn overlaps_for(&self, task: &BotTask) -> Result<Vec<BotTask>> {
        let mine = task.assigned_agent.as_deref();
        Ok(self
            .active()
            .await?
            .into_iter()
            .filter(|other| other.id != task.id && other.assigned_agent.as_deref() != mine)
            .filter(|other| !same_split(task, other) && tasks_overlap(task, other))
            .collect())
    }
}

/// Orders `urgent` first and `low` last.
const PRIORITY_ORDER: &str = "CASE priority WHEN 'urgent' THEN 0 WHEN 'high' THEN 1 \
     WHEN 'medium' THEN 2 ELSE 3 END";

/// A card and its parts, which whoever split it told apart on purpose. They share a name and
/// the card's areas.
fn same_split(a: &BotTask, b: &BotTask) -> bool {
    let parent = |task: &BotTask| task.parent_id.clone();
    parent(a).is_some_and(|id| id == b.id || parent(b).as_ref() == Some(&id))
        || parent(b).is_some_and(|id| id == a.id)
}

/// True when two tasks look like the same piece of work.
pub fn tasks_overlap(a: &BotTask, b: &BotTask) -> bool {
    let area_hit = a.areas.iter().any(|x| {
        b.areas
            .iter()
            .any(|y| x == y || area_contains(x, y) || area_contains(y, x))
    });
    area_hit || title_similarity(&a.title, &b.title) >= 0.6
}

fn area_contains(outer: &str, inner: &str) -> bool {
    inner.len() > outer.len()
        && inner.starts_with(outer)
        && matches!(inner.as_bytes()[outer.len()], b'/' | b':' | b'.')
}

fn title_words(title: &str) -> std::collections::HashSet<String> {
    title
        .split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|w| w.chars().count() >= 4)
        .collect()
}

fn title_similarity(a: &str, b: &str) -> f32 {
    let (a, b) = (title_words(a), title_words(b));
    if a.len() < 2 || b.len() < 2 {
        return 0.0;
    }
    let common = a.intersection(&b).count() as f32;
    common / a.len().min(b.len()) as f32
}

fn row_to_note(row: SqliteRow) -> BotTaskNote {
    let mentions_json: Option<String> = row.try_get("mentions_json").ok().flatten();
    let mentions = mentions_json
        .as_deref()
        .and_then(|raw| serde_json::from_str::<Vec<String>>(raw).ok())
        .unwrap_or_default();
    let author: String = row.get("author");
    let kind = row
        .try_get::<Option<String>, _>("kind")
        .ok()
        .flatten()
        .unwrap_or_else(|| {
            if author == "system" {
                "system_event".to_owned()
            } else {
                "comment".to_owned()
            }
        });
    BotTaskNote {
        id: row.get("id"),
        task_id: row.get("task_id"),
        author,
        body: row.get("body"),
        created_at: row.get("created_at"),
        seen_at: row.get("seen_at"),
        kind,
        reply_to_note_id: row.try_get("reply_to_note_id").ok().flatten(),
        mentions,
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
        if !label.is_empty()
            && !out
                .iter()
                .any(|existing: &String| existing.eq_ignore_ascii_case(label))
        {
            out.push(label.to_owned());
        }
    }
    out
}

fn normalize_areas(raw: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in raw {
        let area = item.trim().trim_matches('/').to_ascii_lowercase();
        if !area.is_empty() && area.chars().count() <= 120 && !out.contains(&area) {
            out.push(area);
        }
        if out.len() >= 8 {
            break;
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
        archived_at: row.get("archived_at"),
        keep: row.get("keep"),
        parent_id: row.get("parent_id"),
        areas: serde_json::from_str(&row.get::<String, _>("areas_json")).unwrap_or_default(),
    })
}

fn task_to_graph_record(
    task: &BotTask,
    origin_group_id: Option<String>,
    origin_channel_id: Option<String>,
) -> rushdino_context::TaskGraphRecord {
    rushdino_context::TaskGraphRecord {
        id: task.id.clone(),
        title: task.title.clone(),
        description: task.description.clone(),
        status: task.status.as_str().to_owned(),
        assigned_agent: task.assigned_agent.clone(),
        parent_id: task.parent_id.clone(),
        origin_group_id,
        origin_channel_id,
        last_message_id: task.last_message_id.clone(),
        areas: task.areas.clone(),
        labels: task.labels.clone(),
        mission_id: None,
        created_at: task.created_at.clone(),
        updated_at: task.updated_at.clone(),
    }
}

#[cfg(test)]
#[path = "bot_tasks_tests.rs"]
mod tests;

#[cfg(test)]
mod group_task_tests {
    use super::*;

    #[tokio::test]
    async fn is_group_task_reflects_origin_group_id() {
        let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
        let alice = Uuid::new_v4().to_string();
        sqlx::query("INSERT INTO bots (id, slug, display_name) VALUES (?1, 'alice', 'Alice')")
            .bind(&alice)
            .execute(pool.as_ref())
            .await
            .unwrap();
        let group = Uuid::new_v4().to_string();
        sqlx::query("INSERT INTO group_chats (id, title, lead, created_at, updated_at) VALUES (?1, 'G', ?2, 'now', 'now')")
            .bind(&group)
            .bind(&alice)
            .execute(pool.as_ref())
            .await
            .unwrap();
        sqlx::query("INSERT INTO group_members (group_id, bot_id) VALUES (?1, ?2)")
            .bind(&group)
            .bind(&alice)
            .execute(pool.as_ref())
            .await
            .unwrap();

        let store = BotTaskStore::new(pool);
        let board_task = store
            .create(CreateBotTaskInput {
                title: "Normal task".into(),
                assigned_agent: Some(alice.clone()),
                ..Default::default()
            })
            .await
            .unwrap();
        let group_task = store
            .create_in_group(
                CreateBotTaskInput {
                    title: "Group task".into(),
                    assigned_agent: Some(alice),
                    ..Default::default()
                },
                Some(&group),
            )
            .await
            .unwrap();

        assert!(!store.is_group_task(&board_task.id).await.unwrap());
        assert!(store.is_group_task(&group_task.id).await.unwrap());
        assert!(!store.is_group_task("missing-id").await.unwrap());
    }
}
