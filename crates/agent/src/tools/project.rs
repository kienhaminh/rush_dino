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
        "Main coordinates Projects through their assigned PM. ensure_pm creates or restores the Project's PM idempotently. dispatch queues a durable Project task and returns its run ID; results and decisions return to Main. list shows Projects and assigned PMs."
    }
    fn parameters(&self) -> Value {
        json!({"type":"object","properties":{"action":{"type":"string","enum":["list","ensure_pm","dispatch"]},"project_id":{"type":"string"},"task":{"type":"string"}},"required":["action"],"additionalProperties":false})
    }
    async fn execute(&self, args: Value) -> Result<String> {
        require_main_agent()?;
        if args["action"] == "list" {
            let rows: Vec<(String,String,Option<String>,Option<String>)> = sqlx::query_as("SELECT p.id,p.name,m.agent_id,m.state FROM projects p LEFT JOIN project_pm m ON m.project_id=p.id ORDER BY p.name")
                .fetch_all(self.0.pool.as_ref()).await?;
            return Ok(json!({"projects":rows.into_iter().map(|(id,name,pm,state)|json!({"id":id,"name":name,"pmAgentId":pm,"pmState":state})).collect::<Vec<_>>()} ).to_string());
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
                "action must be list, ensure_pm or dispatch".into(),
            )),
        }
    }
}
