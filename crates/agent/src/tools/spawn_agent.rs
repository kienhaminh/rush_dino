use std::sync::{Arc, Weak};

use async_trait::async_trait;
use serde_json::{json, Value};

use rushdino_common::{AppError, Result};

use crate::{
    agent_manager::AgentManager,
    project_team::ProjectTeam,
    skill_manager::SkillManager,
    team_ops::{persist_teammate, validate_temperament, PersistTeammateInput},
    tool_registry::{Tool, ToolRegistry},
    tools::agent_team::{authorize_team_actor, validate_capabilities, TeamActor},
};

pub struct SpawnAgentTool {
    agent_manager: Arc<AgentManager>,
    registry: Weak<ToolRegistry>,
    skills: Arc<SkillManager>,
    project_team: Arc<ProjectTeam>,
}

impl SpawnAgentTool {
    pub fn new(
        agent_manager: Arc<AgentManager>,
        registry: Weak<ToolRegistry>,
        skills: Arc<SkillManager>,
        project_team: Arc<ProjectTeam>,
    ) -> Self {
        Self {
            agent_manager,
            registry,
            skills,
            project_team,
        }
    }
}

#[async_trait]
impl Tool for SpawnAgentTool {
    fn name(&self) -> &str {
        "spawn_agents"
    }

    fn description(&self) -> &str {
        "Main creates global teammates when the user requests team changes. Project work reuses the shared agent definitions. Use this when Main needs a reusable agent definition."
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
                "role": {
                    "type": "string",
                    "description": "Legacy Project specialist role; global definitions cannot be Project-scoped"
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
                "model_tier": {
                    "type": "string",
                    "enum": ["fast", "balanced", "deep"],
                    "description": "How much capability this agent's work needs. fast: simple or high-volume work. balanced: ordinary work (the usual choice). deep: deep reasoning or complex coding, and costlier. It resolves to a model of the active provider when the agent runs; omit it only to inherit the profile's default model"
                },
                "temperament": {
                    "type": "string",
                    "description": "The personality this agent is given once and never changes: one primary trait, optionally followed by a secondary trait after a comma. Choose eager, grumpy, diligent, free-spirited, shy, calm, dreamy, mischievous, curious or stern (Vietnamese names such as 'khó tính' or 'chăm chỉ' also work) to fit the work, and write it into the system prompt"
                },
            },
            "required": ["name", "description", "system_prompt", "temperament"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let actor = authorize_team_actor(&self.project_team).await?;
        if matches!(&actor, TeamActor::ProjectPm(_))
            || matches!(
                crate::project_scope::current(),
                Some(crate::project_scope::ProjectScope::Project(_))
            )
        {
            return Err(AppError::Validation(
                "Project work reuses global agents and cannot create agent definitions".into(),
            ));
        }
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
                ));
            }
        };
        let tools = metadata("tools")?;
        let skills = metadata("skills")?;
        let icon = metadata("icon")?;
        let requested_role = metadata("role")?;
        let requested_temperament = metadata("temperament")?;
        let model_tier = metadata("model_tier")?
            .map(|tier| crate::team_ops::validate_model_tier(&tier))
            .transpose()?;
        if description.trim().is_empty() {
            return Err(AppError::Validation(
                "description must not be empty".to_owned(),
            ));
        }
        let (name, description, system_prompt) = match actor {
            TeamActor::Main => {
                if requested_role.is_some() {
                    return Err(AppError::Validation(
                        "role is only used for Project specialists, which Main cannot create as global definitions".into(),
                    ));
                }
                (
                    name.to_owned(),
                    description.to_owned(),
                    system_prompt.to_owned(),
                )
            }
            TeamActor::ProjectPm(_) => unreachable!("Project PM creation is rejected above"),
        };
        let temperament = validate_temperament(&requested_temperament.ok_or_else(|| {
            AppError::Validation(
                "temperament is required: give the new agent a personality, such as \"diligent\" or \"khó tính\""
                    .to_owned(),
            )
        })?)?;
        let registry = self
            .registry
            .upgrade()
            .ok_or_else(|| AppError::Agent("tool registry unavailable".into()))?;
        let resolved_tools = tools
            .as_deref()
            .filter(|tools| !tools.trim().is_empty())
            .or(Some(crate::team_ops::DEFAULT_TEAM_TOOLS));
        validate_capabilities(&registry, &self.skills, resolved_tools, skills.as_deref())?;
        let template = persist_teammate(
            &self.agent_manager,
            PersistTeammateInput {
                name: name.clone(),
                description,
                system_prompt,
                icon: icon.or_else(|| Some("🦖".to_owned())),
                tools,
                skills,
                inbox_enabled,
                create: true,
                temperament: Some(temperament),
                model_tier,
                ..Default::default()
            },
        )?;
        Ok(json!({"status": "created", "agent": template, "displayName": null, "membership": null}).to_string())
    }
}
