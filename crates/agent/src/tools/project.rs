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
        "Find Projects and their assigned PMs with search (query matches name, description, or ID) or list. Use dispatch to send a question or task to the Project's existing PM; results and decisions return to Main. ensure_pm restores a missing or failed PM idempotently."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {"type": "string", "enum": ["list", "search", "ensure_pm", "dispatch"]},
                "query": {"type": "string", "minLength": 1, "description": "Required for search; case-insensitive literal substring of Project name, description, or ID"},
                "project_id": {"type": "string"},
                "task": {"type": "string", "description": "Question or work request for the assigned Project PM"}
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
            let rows: Vec<(String, String, String, Option<String>, Option<String>)> =
                sqlx::query_as(
                    "SELECT p.id, p.name, p.description, m.agent_id, m.state FROM projects p \
                     LEFT JOIN project_pm m ON m.project_id = p.id \
                     ORDER BY p.name, p.id",
                )
                .fetch_all(self.0.pool.as_ref())
                .await?;
            let projects: Vec<_> = rows
                .into_iter()
                .filter(|(id, name, description, _, _)| {
                    query.as_ref().is_none_or(|query| {
                        name.to_lowercase().contains(query)
                            || description.to_lowercase().contains(query)
                            || id.to_lowercase().contains(query)
                    })
                })
                .map(|(id, name, description, pm, state)| {
                    json!({"id":id,"name":name,"description":description,"pmAgentId":pm,"pmState":state})
                })
                .collect();
            return Ok(json!({"projects": projects}).to_string());
        }
        let project = args["project_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| AppError::Validation("project_id is required".into()))?;
        match args["action"].as_str() {
            Some("ensure_pm") => Ok(json!(self.0.team.ensure_pm(project).await?).to_string()),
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
                "action must be list, search, ensure_pm or dispatch".into(),
            )),
        }
    }
}
