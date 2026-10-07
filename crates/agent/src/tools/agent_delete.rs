use std::sync::Arc;

use async_trait::async_trait;
use rushdino_common::{AppError, Result};
use serde_json::{json, Value};

use crate::{
    agent_manager::AgentManager,
    project_team::ProjectTeam,
    safety::{ItemKind, Safety},
    team_ops::normalize_agent_name,
    tool_registry::Tool,
    tools::agent_team::require_main_agent,
};

pub struct AgentDeleteTool {
    manager: Arc<AgentManager>,
    safety: Arc<Safety>,
    project_team: Arc<ProjectTeam>,
}

impl AgentDeleteTool {
    pub fn new(
        manager: Arc<AgentManager>,
        safety: Arc<Safety>,
        project_team: Arc<ProjectTeam>,
    ) -> Self {
        Self {
            manager,
            safety,
            project_team,
        }
    }
}

#[async_trait]
impl Tool for AgentDeleteTool {
    fn name(&self) -> &str {
        "agent_delete"
    }
    fn description(&self) -> &str {
        "Main agent only: delete an existing teammate's saved template and entire local workspace, including its files. Inspect the teammate with agent_team action=get before choosing its name."
    }
    fn parameters(&self) -> Value {
        json!({"type":"object","properties":{"name":{"type":"string","minLength":1,"description":"Exact name of the existing teammate whose template and entire local workspace will be deleted"}},"required":["name"],"additionalProperties":false})
    }
    async fn execute(&self, args: Value) -> Result<String> {
        require_main_agent()?;
        if matches!(
            crate::project_scope::current(),
            Some(crate::project_scope::ProjectScope::Project(_))
        ) {
            return Err(AppError::Validation(
                "Project work cannot delete shared agent definitions".into(),
            ));
        }
        let object = args.as_object().ok_or_else(|| {
            AppError::Validation("agent_delete requires an object with only name".into())
        })?;
        if object.keys().any(|key| key != "name") {
            return Err(AppError::Validation(
                "agent_delete accepts only name; omit action and other fields".into(),
            ));
        }
        let name = args["name"]
            .as_str()
            .map(normalize_agent_name)
            .filter(|name| !name.is_empty())
            .ok_or_else(|| {
                AppError::Validation("agent_delete requires a nonempty teammate name".into())
            })?;
        if self.manager.get(&name).is_none() {
            return Err(AppError::NotFound(format!(
                "unknown agent: {name}; use agent_team action=list to find a member"
            )));
        }
        if self.project_team.project_of_pm(&name).await?.is_some() {
            return Err(AppError::Conflict(format!(
                "cannot delete assigned Project PM {name} without reassignment"
            )));
        }
        if !self.project_team.owners_of(&name).await?.is_empty() {
            return Err(AppError::Conflict(format!(
                "cannot delete global agent {name} while it is assigned to a Project"
            )));
        }
        self.manager.delete(&name)?;
        self.safety.auto_pause.reset(ItemKind::Agent, &name).await?;
        Ok(json!({"status":"deleted","name":name}).to_string())
    }
}
