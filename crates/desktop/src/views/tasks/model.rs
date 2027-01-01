//! Shared team task model matching `GET /api/tasks` (`{ "items": [Task] }`).

use serde::Deserialize;

use crate::theme::{DotTone, TagTone};

#[derive(Debug, Deserialize)]
pub(super) struct TaskListResponse {
    #[serde(default)]
    pub items: Vec<Task>,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum TaskStatus {
    #[default]
    Open,
    InProgress,
    Done,
    Blocked,
    Cancelled,
}

impl TaskStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::InProgress => "In progress",
            Self::Blocked => "Blocked",
            Self::Done => "Done",
            Self::Cancelled => "Cancelled",
        }
    }

    pub fn dot_tone(self) -> DotTone {
        match self {
            Self::Open => DotTone::Idle,
            Self::InProgress => DotTone::Live,
            Self::Blocked => DotTone::Bad,
            Self::Done => DotTone::Ok,
            Self::Cancelled => DotTone::Idle,
        }
    }

    pub fn can_cancel(self) -> bool {
        matches!(self, Self::Open | Self::InProgress | Self::Blocked)
    }
}

#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(super) enum TaskPriority {
    Low,
    #[default]
    Normal,
    High,
}

impl TaskPriority {
    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Normal => "Normal",
            Self::High => "High",
        }
    }

    pub fn tag_tone(self) -> TagTone {
        match self {
            Self::High => TagTone::Attention,
            Self::Normal | Self::Low => TagTone::Neutral,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Task {
    pub id: String,
    pub title: String,
    pub scope: String,
    #[serde(default)]
    pub acceptance_criteria: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub depends_on: Vec<String>,
    #[serde(default)]
    pub resources: Vec<String>,
    #[serde(default)]
    pub priority: TaskPriority,
    #[serde(default)]
    pub status: TaskStatus,
    #[serde(default)]
    pub created_by: String,
    #[serde(default)]
    pub assigned_to: Option<String>,
    #[serde(default)]
    pub result: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

/// Ordered status groups displayed in the Tasks list.
pub(super) const STATUS_GROUPS: [TaskStatus; 5] = [
    TaskStatus::InProgress,
    TaskStatus::Blocked,
    TaskStatus::Open,
    TaskStatus::Done,
    TaskStatus::Cancelled,
];

/// Returns tasks matching `status`, ordered high-priority first.
pub(super) fn tasks_in_status(tasks: &[Task], status: TaskStatus) -> Vec<&Task> {
    let mut items: Vec<&Task> = tasks.iter().filter(|t| t.status == status).collect();
    items.sort_by_key(|t| match t.priority {
        TaskPriority::High => 0,
        TaskPriority::Normal => 1,
        TaskPriority::Low => 2,
    });
    items
}

/// Parses comma-separated tags or resources into a clean deduplicated list.
pub(super) fn split_csv(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for piece in raw.split(',') {
        let trimmed = piece.trim();
        if !trimmed.is_empty() && !out.iter().any(|existing| existing == trimmed) {
            out.push(trimmed.to_owned());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deserializes_server_task_list_response_with_dependencies_and_resources() {
        let raw = r#"{
            "items": [{
                "id": "t-1",
                "title": "Add task permissions",
                "scope": "Enforce tasks:create on TaskTool",
                "acceptanceCriteria": "Unit tests pass",
                "tags": ["rust", "backend"],
                "dependsOn": ["t-0"],
                "resources": ["crates/agent/src/tools/task.rs"],
                "priority": "high",
                "status": "in_progress",
                "createdBy": "pm",
                "assignedTo": "backend",
                "result": null,
                "error": null
            }]
        }"#;
        let list: TaskListResponse = serde_json::from_str(raw).unwrap();
        assert_eq!(list.items.len(), 1);
        let task = &list.items[0];
        assert_eq!(task.status, TaskStatus::InProgress);
        assert_eq!(task.priority, TaskPriority::High);
        assert_eq!(task.depends_on, vec!["t-0"]);
        assert_eq!(task.resources, vec!["crates/agent/src/tools/task.rs"]);
        assert!(task.status.can_cancel());
    }

    #[test]
    fn orders_high_priority_tasks_first_within_each_status_group() {
        let low = Task {
            id: "1".into(),
            title: "Docs".into(),
            scope: "Update readme".into(),
            acceptance_criteria: String::new(),
            tags: vec![],
            depends_on: vec![],
            resources: vec![],
            priority: TaskPriority::Low,
            status: TaskStatus::Open,
            created_by: "main".into(),
            assigned_to: None,
            result: None,
            error: None,
        };
        let high = Task {
            id: "2".into(),
            title: "Fix lock".into(),
            priority: TaskPriority::High,
            ..low.clone()
        };
        let tasks = vec![low, high];
        let open = tasks_in_status(&tasks, TaskStatus::Open);
        assert_eq!(open.len(), 2);
        assert_eq!(open[0].id, "2");
        assert_eq!(open[1].id, "1");
    }

    #[test]
    fn split_csv_trims_and_deduplicates_entries() {
        assert_eq!(
            split_csv(" rust, backend , rust,  "),
            vec!["rust", "backend"]
        );
    }
}
