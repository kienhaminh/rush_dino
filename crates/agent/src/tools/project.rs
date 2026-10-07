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

#[async_trait]
impl Tool for ProjectTool {
    fn name(&self) -> &str {
        "project"
    }
    fn description(&self) -> &str {
        "Find Projects with search (query matches name, description, or ID) or list. Dispatch a durable Project request coordinated by Main using existing teammates selected by role; results return to the originating conversation."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {"type": "string", "enum": ["list", "search", "dispatch"]},
                "query": {"type": "string", "minLength": 1, "description": "Required for search; case-insensitive literal substring of Project name, description, or ID"},
                "project_id": {"type": "string"},
                "task": {"type": "string", "description": "Question or work request for Main in this Project context"}
            },
            "required": ["action"],
            "additionalProperties": false
        })
    }
    async fn execute(&self, args: Value) -> Result<String> {
        require_main_agent()?;
        let action = args["action"].as_str().unwrap_or_default();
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
            let rows: Vec<(String, String, String)> =
                sqlx::query_as("SELECT id, name, description FROM projects ORDER BY name, id")
                    .fetch_all(self.0.pool.as_ref())
                    .await?;
            let projects: Vec<_> = rows
                .into_iter()
                .filter(|(id, name, description)| {
                    query.as_ref().is_none_or(|query| {
                        name.to_lowercase().contains(query)
                            || description.to_lowercase().contains(query)
                            || id.to_lowercase().contains(query)
                    })
                })
                .map(|(id, name, description)| {
                    json!({"id":id,"name":name,"description":description})
                })
                .collect();
            return Ok(json!({"projects": projects}).to_string());
        }
        let project = args["project_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| AppError::Validation("project_id is required".into()))?;
        match args["action"].as_str() {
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
            _ => Err(AppError::Validation(
                "action must be list, search or dispatch".into(),
            )),
        }
    }
}
