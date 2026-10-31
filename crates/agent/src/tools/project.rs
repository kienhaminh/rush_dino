use std::sync::Arc;

use async_trait::async_trait;
use rushdino_common::{AppError, Result};
use serde_json::{json, Value};

use crate::{
    project_requests::ProjectRequests,
    tool_registry::Tool,
    tools::{agent_team::require_main_agent, bash::current_tool_execution_context},
};

pub struct ProjectTool(pub Arc<ProjectRequests>);

const PROJECT_ACTIONS: [&str; 7] = [
    "list",
    "search",
    "create",
    "update",
    "dispatch",
    "remove",
    "remove_folder",
];
const DESCRIPTION: &str = "Find Projects with search (query matches name, description, or ID) or list. Dispatch a durable Project request coordinated by Main using existing teammates selected by role; results return to the originating conversation. remove permanently deletes the Project's RushDino records (Tasks, Library index, Specs and folder links); remove_folder unlinks one of its folders (folder_id from the Project's folders). Files in linked folders stay on disk. Confirm the Project or folder with the user first, unless they already named it and asked to remove it; ask once, not again after their yes. To link a folder, use the `command` tool's project.folder.link. create makes an empty Project from name (and optional description); update renames it or changes its description. Then link its folders with project.folder.link.";

/// A new Project with no folders; folders are linked afterwards with the
/// `project.folder.link` command, which also indexes them.
async fn create_project(pool: &sqlx::SqlitePool, name: &str, description: &str) -> Result<Value> {
    let id = format!("proj_{}", &uuid::Uuid::new_v4().simple().to_string()[..16]);
    let now = chrono::Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT INTO projects (id, name, description, path, created_at, updated_at) \
         VALUES (?, ?, ?, '', ?, ?)",
    )
    .bind(&id)
    .bind(name)
    .bind(description)
    .bind(&now)
    .bind(&now)
    .execute(pool)
    .await?;
    Ok(
        json!({"status":"created","projectId":id,"name":name,"description":description,"folders":[]}),
    )
}

/// Renames a Project or changes its description; omitted fields stay.
async fn update_project(
    pool: &sqlx::SqlitePool,
    id: &str,
    name: Option<&str>,
    description: Option<&str>,
) -> Result<Value> {
    let updated = sqlx::query(
        "UPDATE projects SET name = COALESCE(?, name), description = COALESCE(?, description), \
         updated_at = ? WHERE id = ?",
    )
    .bind(name)
    .bind(description)
    .bind(chrono::Utc::now().to_rfc3339())
    .bind(id)
    .execute(pool)
    .await?;
    if updated.rows_affected() == 0 {
        return Err(AppError::NotFound(format!("project {id} not found")));
    }
    let (name, description): (String, String) =
        sqlx::query_as("SELECT name, description FROM projects WHERE id = ?")
            .bind(id)
            .fetch_one(pool)
            .await?;
    Ok(json!({"status":"updated","projectId":id,"name":name,"description":description}))
}

/// Projects matching `query` (lowercase), each with the folders that
/// remove_folder can unlink.
async fn project_summaries(pool: &sqlx::SqlitePool, query: Option<&str>) -> Result<Vec<Value>> {
    let rows: Vec<(String, String, String)> =
        sqlx::query_as("SELECT id, name, description FROM projects ORDER BY name, id")
            .fetch_all(pool)
            .await?;
    let mut projects = Vec::new();
    for (id, name, description) in rows {
        if query.is_some_and(|query| {
            !name.to_lowercase().contains(query)
                && !description.to_lowercase().contains(query)
                && !id.to_lowercase().contains(query)
        }) {
            continue;
        }
        let folders: Vec<(String, String, String)> = sqlx::query_as(
            "SELECT id, path, name FROM project_folders WHERE project_id = ? ORDER BY created_at, id",
        )
        .bind(&id)
        .fetch_all(pool)
        .await?;
        let folders: Vec<Value> = folders
            .into_iter()
            .map(|(id, path, name)| json!({"id":id,"path":path,"name":name}))
            .collect();
        projects.push(json!({"id":id,"name":name,"description":description,"folders":folders}));
    }
    Ok(projects)
}

#[async_trait]
impl Tool for ProjectTool {
    fn name(&self) -> &str {
        "project"
    }
    fn description(&self) -> &str {
        DESCRIPTION
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {"type": "string", "enum": PROJECT_ACTIONS},
                "query": {"type": "string", "minLength": 1, "description": "Required for search; case-insensitive literal substring of Project name, description, or ID"},
                "project_id": {"type": "string", "description": "Required for update, dispatch, remove and remove_folder"},
                "name": {"type": "string", "minLength": 1, "description": "Required for create; the new name for update"},
                "description": {"type": "string", "description": "Optional for create and update"},
                "folder_id": {"type": "string", "description": "Required for remove_folder"},
                "task": {"type": "string", "description": "Question or work request for Main in this Project context"}
            },
            "required": ["action"],
            "additionalProperties": false
        })
    }
    async fn execute(&self, args: Value) -> Result<String> {
        require_main_agent()?;
        let action = args["action"].as_str().unwrap_or_default();
        if !PROJECT_ACTIONS.contains(&action) {
            return Err(AppError::Validation(format!(
                "action must be one of {}",
                PROJECT_ACTIONS.join(", ")
            )));
        }
        let name = args["name"].as_str().map(str::trim);
        if name == Some("") {
            return Err(AppError::Validation("name cannot be empty".into()));
        }
        let description = args["description"].as_str().map(str::trim);
        if action == "create" {
            let name = name.ok_or_else(|| AppError::Validation("create requires a name".into()))?;
            let created =
                create_project(self.0.pool.as_ref(), name, description.unwrap_or_default()).await?;
            return Ok(created.to_string());
        }
        if matches!(action, "list" | "search") {
            let query = if action == "search" {
                Some(
                    args["query"]
                        .as_str()
                        .map(str::trim)
                        .filter(|query| !query.is_empty())
                        .ok_or_else(|| {
                            AppError::Validation("search requires a nonempty query".into())
                        })?
                        .to_lowercase(),
                )
            } else {
                None
            };
            let projects = project_summaries(self.0.pool.as_ref(), query.as_deref()).await?;
            return Ok(json!({"projects": projects}).to_string());
        }
        let project = args["project_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| AppError::Validation("project_id is required".into()))?;
        match args["action"].as_str() {
            Some("update") => {
                if name.is_none() && description.is_none() {
                    return Err(AppError::Validation(
                        "update requires name or description".into(),
                    ));
                }
                Ok(
                    update_project(self.0.pool.as_ref(), project, name, description)
                        .await?
                        .to_string(),
                )
            }
            Some("dispatch") => {
                let task = args["task"]
                    .as_str()
                    .ok_or_else(|| AppError::Validation("task is required".into()))?;
                let ctx = current_tool_execution_context()
                    .ok_or_else(|| AppError::Validation("Main context required".into()))?;
                let origin = ctx
                    .conversation_id
                    .as_deref()
                    .ok_or_else(|| AppError::Validation("Main conversation required".into()))?;
                let run = self
                    .0
                    .enqueue(
                        project,
                        origin,
                        ctx.session_id.as_deref().unwrap_or("main-project"),
                        task,
                        ctx.run_id.as_deref(),
                        false,
                    )
                    .await?;
                Ok(json!({"status":"queued","runId":run.id,"projectId":project}).to_string())
            }
            Some("remove") => {
                let removed =
                    crate::project_removal::remove_project(self.0.pool.as_ref(), project).await?;
                Ok(json!({"status":"removed","projectId":project,"name":removed.name,"filesKeptOnDisk":removed.kept_paths}).to_string())
            }
            Some("remove_folder") => {
                let folder = args["folder_id"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| AppError::Validation("folder_id is required".into()))?;
                let path = crate::project_removal::remove_project_folder(
                    self.0.pool.as_ref(),
                    project,
                    folder,
                )
                .await?;
                Ok(json!({"status":"unlinked","projectId":project,"folderId":folder,"fileKeptOnDisk":path}).to_string())
            }
            _ => unreachable!("actions are checked above"),
        }
    }
}

#[cfg(test)]
#[path = "project_tests.rs"]
mod tests;
