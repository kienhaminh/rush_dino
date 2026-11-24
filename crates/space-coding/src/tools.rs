use std::sync::Arc;

use async_trait::async_trait;
use rushdino_agent::tool_registry::Tool;
use rushdino_common::{AppError, Result};
use rushdino_space::SpaceReader;
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::Row;

const DEFAULT_LIMIT: i64 = 50;
const MAX_LIMIT: i64 = 100;

pub fn main_tools(reader: SpaceReader) -> Vec<Arc<dyn Tool>> {
    vec![
        Arc::new(ListReposTool(reader.clone())),
        Arc::new(ListTasksTool(reader.clone())),
        Arc::new(GetTaskTool(reader.clone())),
        Arc::new(ListRunsTool(reader)),
    ]
}

fn parse_limit(args: &Value) -> Result<i64> {
    match args.get("limit") {
        None | Some(Value::Null) => Ok(DEFAULT_LIMIT),
        Some(value) => value
            .as_i64()
            .filter(|limit| (1..=MAX_LIMIT).contains(limit))
            .ok_or_else(|| {
                AppError::Validation(format!("limit must be an integer from 1 to {MAX_LIMIT}"))
            }),
    }
}

fn optional_nonempty_str<'a>(args: &'a Value, key: &str) -> Result<Option<&'a str>> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => {
            let text = value
                .as_str()
                .ok_or_else(|| AppError::Validation(format!("{key} must be a string")))?
                .trim();
            Ok((!text.is_empty()).then_some(text))
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RepoRow {
    id: String,
    name: String,
    path: String,
    default_branch: String,
    description: String,
    created_at: String,
    updated_at: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WorkItemRow {
    id: String,
    repo_id: String,
    title: String,
    description: String,
    status: String,
    priority: String,
    assigned_agent: Option<String>,
    branch_name: Option<String>,
    proof_summary: Option<String>,
    created_at: String,
    updated_at: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RunRow {
    id: String,
    work_item_id: String,
    agent_id: String,
    status: String,
    summary: String,
    verification_output: String,
    started_at: String,
    finished_at: Option<String>,
}

fn map_work_item(row: &sqlx::sqlite::SqliteRow) -> WorkItemRow {
    WorkItemRow {
        id: row.get("id"),
        repo_id: row.get("repo_id"),
        title: row.get("title"),
        description: row.get("description"),
        status: row.get("status"),
        priority: row.get("priority"),
        assigned_agent: row.get("assigned_agent"),
        branch_name: row.get("branch_name"),
        proof_summary: row.get("proof_summary"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
    }
}

fn map_run(row: &sqlx::sqlite::SqliteRow) -> RunRow {
    RunRow {
        id: row.get("id"),
        work_item_id: row.get("work_item_id"),
        agent_id: row.get("agent_id"),
        status: row.get("status"),
        summary: row.get("summary"),
        verification_output: row.get("verification_output"),
        started_at: row.get("started_at"),
        finished_at: row.get("finished_at"),
    }
}

struct ListReposTool(SpaceReader);

#[async_trait]
impl Tool for ListReposTool {
    fn name(&self) -> &str {
        "coding_list_repos"
    }

    fn description(&self) -> &str {
        "List repositories tracked by the coding Space (read-only)."
    }

    fn concurrency_safe(&self) -> bool {
        true
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "limit": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": MAX_LIMIT
                }
            },
            "additionalProperties": false
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let limit = parse_limit(&args)?;
        let rows = sqlx::query(
            "SELECT id, name, path, default_branch, description, created_at, updated_at
             FROM coding_repos
             ORDER BY updated_at DESC, id ASC
             LIMIT ?1",
        )
        .bind(limit)
        .fetch_all(self.0.pool())
        .await?;
        let repos: Vec<RepoRow> = rows
            .into_iter()
            .map(|row| RepoRow {
                id: row.get("id"),
                name: row.get("name"),
                path: row.get("path"),
                default_branch: row.get("default_branch"),
                description: row.get("description"),
                created_at: row.get("created_at"),
                updated_at: row.get("updated_at"),
            })
            .collect();
        Ok(json!({ "repos": repos }).to_string())
    }
}

struct ListTasksTool(SpaceReader);

#[async_trait]
impl Tool for ListTasksTool {
    fn name(&self) -> &str {
        "coding_list_tasks"
    }

    fn description(&self) -> &str {
        "List work items in the coding Space, optionally filtered by repo_id or status (read-only)."
    }

    fn concurrency_safe(&self) -> bool {
        true
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "repo_id": { "type": "string" },
                "status": { "type": "string" },
                "limit": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": MAX_LIMIT
                }
            },
            "additionalProperties": false
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let repo_id = optional_nonempty_str(&args, "repo_id")?;
        let status = optional_nonempty_str(&args, "status")?;
        let limit = parse_limit(&args)?;
        let rows = sqlx::query(
            "SELECT id, repo_id, title, description, status, priority, assigned_agent, branch_name, proof_summary, created_at, updated_at
             FROM coding_work_items
             WHERE (?1 IS NULL OR repo_id = ?1)
               AND (?2 IS NULL OR status = ?2)
             ORDER BY updated_at DESC, id ASC
             LIMIT ?3",
        )
        .bind(repo_id)
        .bind(status)
        .bind(limit)
        .fetch_all(self.0.pool())
        .await?;
        let tasks: Vec<WorkItemRow> = rows.iter().map(map_work_item).collect();
        Ok(json!({ "tasks": tasks }).to_string())
    }
}

struct GetTaskTool(SpaceReader);

#[async_trait]
impl Tool for GetTaskTool {
    fn name(&self) -> &str {
        "coding_get_task"
    }

    fn description(&self) -> &str {
        "Get one coding Space work item by id along with its recorded runs (read-only)."
    }

    fn concurrency_safe(&self) -> bool {
        true
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "id": { "type": "string" }
            },
            "required": ["id"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let id = optional_nonempty_str(&args, "id")?
            .ok_or_else(|| AppError::Validation("id is required".to_owned()))?;
        let row = sqlx::query(
            "SELECT id, repo_id, title, description, status, priority, assigned_agent, branch_name, proof_summary, created_at, updated_at
             FROM coding_work_items
             WHERE id = ?1",
        )
        .bind(id)
        .fetch_optional(self.0.pool())
        .await?
        .ok_or_else(|| AppError::NotFound(format!("coding work item `{id}` not found")))?;
        let task = map_work_item(&row);
        let run_rows = sqlx::query(
            "SELECT id, work_item_id, agent_id, status, summary, verification_output, started_at, finished_at
             FROM coding_runs
             WHERE work_item_id = ?1
             ORDER BY started_at DESC, id ASC
             LIMIT 50",
        )
        .bind(id)
        .fetch_all(self.0.pool())
        .await?;
        let runs: Vec<RunRow> = run_rows.iter().map(map_run).collect();
        Ok(json!({ "task": task, "runs": runs }).to_string())
    }
}

struct ListRunsTool(SpaceReader);

#[async_trait]
impl Tool for ListRunsTool {
    fn name(&self) -> &str {
        "coding_list_runs"
    }

    fn description(&self) -> &str {
        "List execution runs recorded in the coding Space, optionally filtered by work_item_id or status (read-only)."
    }

    fn concurrency_safe(&self) -> bool {
        true
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "work_item_id": { "type": "string" },
                "status": { "type": "string" },
                "limit": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": MAX_LIMIT
                }
            },
            "additionalProperties": false
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let work_item_id = optional_nonempty_str(&args, "work_item_id")?;
        let status = optional_nonempty_str(&args, "status")?;
        let limit = parse_limit(&args)?;
        let rows = sqlx::query(
            "SELECT id, work_item_id, agent_id, status, summary, verification_output, started_at, finished_at
             FROM coding_runs
             WHERE (?1 IS NULL OR work_item_id = ?1)
               AND (?2 IS NULL OR status = ?2)
             ORDER BY started_at DESC, id ASC
             LIMIT ?3",
        )
        .bind(work_item_id)
        .bind(status)
        .bind(limit)
        .fetch_all(self.0.pool())
        .await?;
        let runs: Vec<RunRow> = rows.iter().map(map_run).collect();
        Ok(json!({ "runs": runs }).to_string())
    }
}
