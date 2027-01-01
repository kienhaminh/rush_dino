//! Domain types for shared team tasks with full scope, acceptance criteria, and lifecycle state.
use std::{fmt, str::FromStr};

use chrono::{DateTime, Utc};
use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};

const TASK_PROMPT: &str = include_str!("../prompts/task.md");

/// Lifecycle state of a shared team [`Task`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    #[default]
    Open,
    InProgress,
    Done,
    Blocked,
    Cancelled,
}

impl TaskStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::InProgress => "in_progress",
            Self::Done => "done",
            Self::Blocked => "blocked",
            Self::Cancelled => "cancelled",
        }
    }
}

impl fmt::Display for TaskStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for TaskStatus {
    type Err = AppError;

    fn from_str(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "open" => Ok(Self::Open),
            "in_progress" => Ok(Self::InProgress),
            "done" => Ok(Self::Done),
            "blocked" => Ok(Self::Blocked),
            "cancelled" => Ok(Self::Cancelled),
            other => Err(AppError::Validation(format!(
                "unknown task status '{other}'"
            ))),
        }
    }
}

/// Relative urgency controlling which open tasks peers claim first.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskPriority {
    Low,
    #[default]
    Normal,
    High,
}

impl TaskPriority {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Normal => "normal",
            Self::High => "high",
        }
    }
}

impl fmt::Display for TaskPriority {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for TaskPriority {
    type Err = AppError;

    fn from_str(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "low" => Ok(Self::Low),
            "normal" => Ok(Self::Normal),
            "high" => Ok(Self::High),
            other => Err(AppError::Validation(format!(
                "unknown task priority '{other}'"
            ))),
        }
    }
}

/// One persisted self-contained team task in SQLite `tasks`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    pub title: String,
    pub scope: String,
    pub acceptance_criteria: String,
    pub tags: Vec<String>,
    pub depends_on: Vec<String>,
    pub resources: Vec<String>,
    pub priority: TaskPriority,
    pub status: TaskStatus,
    pub created_by: String,
    pub assigned_to: Option<String>,
    pub session_id: Option<String>,
    pub trace_id: Option<String>,
    pub result: Option<String>,
    pub error: Option<String>,
    pub created_at: DateTime<Utc>,
    pub claimed_at: Option<DateTime<Utc>>,
    pub completed_at: Option<DateTime<Utc>>,
    pub updated_at: DateTime<Utc>,
}

impl Task {
    /// Formats the complete task brief sent to the isolated session of the peer that claimed it.
    pub fn execution_prompt(&self) -> String {
        self.execution_prompt_with_deps(&[])
    }

    /// Formats the task brief including results from completed `depends_on` predecessor tasks.
    pub fn execution_prompt_with_deps(&self, completed_deps: &[Task]) -> String {
        let mut parts = vec![
            TASK_PROMPT.trim().to_owned(),
            format!(
                "Task ID: {}\nTitle: {}\nPriority: {}\nCreated by: {}",
                self.id, self.title, self.priority, self.created_by
            ),
        ];
        if !self.tags.is_empty() {
            parts.push(format!("Tags: {}", self.tags.join(", ")));
        }
        if !self.resources.is_empty() {
            parts.push(format!("Locked resources: {}", self.resources.join(", ")));
        }
        parts.push(format!("Scope:\n{}", self.scope.trim()));
        if !self.acceptance_criteria.trim().is_empty() {
            parts.push(format!(
                "Acceptance Criteria:\n{}",
                self.acceptance_criteria.trim()
            ));
        }
        if !completed_deps.is_empty() {
            let summaries: Vec<String> = completed_deps
                .iter()
                .map(|dep| {
                    let result = dep.result.as_deref().unwrap_or("Completed.").trim();
                    format!("- {} ({}): {result}", dep.title, dep.id)
                })
                .collect();
            parts.push(format!(
                "Completed prerequisite tasks:\n{}",
                summaries.join("\n")
            ));
        }
        parts.join("\n\n")
    }

    /// Returns `true` if any resource key/path in `a` matches or nests inside any entry in `b`.
    pub fn resources_overlap(a: &[String], b: &[String]) -> bool {
        if a.is_empty() || b.is_empty() {
            return false;
        }
        for left in a {
            let l = normalize_resource(left);
            if l.is_empty() {
                continue;
            }
            for right in b {
                let r = normalize_resource(right);
                if r.is_empty() {
                    continue;
                }
                if paths_overlap(&l, &r) {
                    return true;
                }
            }
        }
        false
    }
}

fn normalize_resource(raw: &str) -> String {
    let mut s = raw.trim().replace('\\', "/");
    while let Some(stripped) = s.strip_prefix("./") {
        s = stripped.to_owned();
    }
    while s.ends_with('/') && s.len() > 1 {
        s.pop();
    }
    s.to_ascii_lowercase()
}

fn paths_overlap(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let is_prefix = |parent: &str, child: &str| {
        child
            .strip_prefix(parent)
            .is_some_and(|rest| rest.starts_with('/'))
    };
    is_prefix(a, b) || is_prefix(b, a)
}

/// Input for creating a new [`Task`].
#[derive(Debug, Clone)]
pub struct NewTask {
    pub title: String,
    pub scope: String,
    pub acceptance_criteria: String,
    pub tags: Vec<String>,
    pub priority: TaskPriority,
    pub created_by: String,
    pub assigned_to: Option<String>,
    pub depends_on: Vec<String>,
    pub resources: Vec<String>,
}

/// Partial update for an existing [`Task`].
/// Outer `Option` controls whether to touch the field; inner `Option` sets or clears `assigned_to`.
#[derive(Debug, Clone, Default)]
pub struct TaskUpdate {
    pub title: Option<String>,
    pub scope: Option<String>,
    pub acceptance_criteria: Option<String>,
    pub tags: Option<Vec<String>>,
    pub priority: Option<TaskPriority>,
    pub assigned_to: Option<Option<String>>,
    pub depends_on: Option<Vec<String>>,
    pub resources: Option<Vec<String>>,
}

/// Filter parameters for [`super::TaskStore::list`].
#[derive(Debug, Clone, Default)]
pub struct TaskQuery {
    pub status: Option<TaskStatus>,
    pub assigned_to: Option<String>,
    pub created_by: Option<String>,
    pub limit: Option<usize>,
}
