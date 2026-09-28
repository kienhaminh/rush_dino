use std::sync::{Arc, Weak};

use async_trait::async_trait;
use serde_json::{json, Value};

use rushdino_common::{AppError, Result};

use crate::{
    agent_manager::AgentManager,
    skill_manager::SkillManager,
    team_ops::{persist_teammate, PersistTeammateInput},
    tool_registry::{Tool, ToolRegistry},
    tools::agent_team::{require_main_agent, validate_capabilities},
};

pub struct SpawnAgentTool {
    agent_manager: Arc<AgentManager>,
    registry: Weak<ToolRegistry>,
    skills: Arc<SkillManager>,
}

impl SpawnAgentTool {
    pub fn new(
        agent_manager: Arc<AgentManager>,
        registry: Weak<ToolRegistry>,
        skills: Arc<SkillManager>,
    ) -> Self {
        Self {
            agent_manager,
            registry,
            skills,
        }
    }
}

#[async_trait]
impl Tool for SpawnAgentTool {
    fn name(&self) -> &str {
        "spawn_agents"
    }

    fn description(&self) -> &str {
        "Main agent only: create a new custom agent template. The agent will be saved as a Markdown file \
         and immediately available for delegation. Use this when no existing agent \
         fits the user's specialized need."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "name": {
                    "type": "string",
                    "description": "Unique dinosaur member name (e.g. 'pocket-rex'); normalized to kebab-case"
                },
                "description": {
                    "type": "string",
                    "description": "One-sentence description of this agent's domain"
                },
                "system_prompt": {
                    "type": "string",
                    "description": "Full system prompt for this agent"
                },
                "tools": {
                    "type": "string",
                    "description": "Comma-separated registered tool names; defaults to agent_inbox"
                },
                "skills": {
                    "type": "string",
                    "description": "Comma-separated installed skill names"
                },
                "inbox_enabled": {
                    "type": "boolean",
                    "description": "Receive delegated inbox work (default true)"
                },
                "icon": {
                    "type": "string",
                    "description": "Optional emoji icon for the agent"
                },
            },
            "required": ["name", "description", "system_prompt"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        require_main_agent()?;
        let name = args
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("name is required".to_owned()))?;
        let description = args
            .get("description")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("description is required".to_owned()))?;
        let system_prompt = args
            .get("system_prompt")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("system_prompt is required".to_owned()))?;
        if system_prompt.trim().is_empty() {
            return Err(AppError::Validation(
                "system_prompt must not be empty".to_owned(),
            ));
        }
        let metadata = |key: &str| -> Result<Option<String>> {
            match args.get(key) {
                None | Some(Value::Null) => Ok(None),
                Some(Value::String(value)) if !value.contains(['\n', '\r']) => {
                    Ok(Some(value.clone()))
                }
                _ => Err(AppError::Validation(format!(
                    "{key} must be a single-line string"
                ))),
            }
        };
        let inbox_enabled = match args.get("inbox_enabled") {
            None => None,
            Some(Value::Bool(value)) => Some(*value),
            _ => {
                return Err(AppError::Validation(
                    "inbox_enabled must be a boolean".to_owned(),
                ))
            }
        };
        let tools = metadata("tools")?;
        let skills = metadata("skills")?;
        let registry = self
            .registry
            .upgrade()
            .ok_or_else(|| AppError::Agent("tool registry unavailable".into()))?;
        validate_capabilities(
            &registry,
            &self.skills,
            tools
                .as_deref()
                .filter(|tools| !tools.trim().is_empty())
                .or(Some(crate::team_ops::DEFAULT_TEAM_TOOLS)),
            skills.as_deref(),
        )?;
        let template = persist_teammate(
            &self.agent_manager,
            PersistTeammateInput {
                name: name.to_owned(),
                description: description.to_owned(),
                system_prompt: system_prompt.to_owned(),
                icon: metadata("icon")?.or_else(|| Some("🦖".to_owned())),
                tools,
                skills,
                inbox_enabled,
                create: true,
                ..Default::default()
            },
        )?;
        Ok(json!({"status": "created", "agent": template}).to_string())
    }
}
