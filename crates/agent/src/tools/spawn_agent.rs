use std::sync::{Arc, Weak};

use async_trait::async_trait;
use serde_json::{json, Value};

use rushdino_common::{AppError, Result};

use crate::{
    agent_manager::AgentManager,
    project_team::{pm_agent_id, ProjectTeam},
    skill_manager::SkillManager,
    team_ops::{persist_teammate, validate_temperament, PersistTeammateInput},
    tool_registry::{Tool, ToolRegistry},
    tools::agent_team::{
        authorize_team_actor, validate_capabilities, validate_project_specialist_capabilities,
        TeamActor,
    },
    trust::TrustStore,
};

pub struct SpawnAgentTool {
    agent_manager: Arc<AgentManager>,
    registry: Weak<ToolRegistry>,
    skills: Arc<SkillManager>,
    project_team: Arc<ProjectTeam>,
    trust: Arc<TrustStore>,
}

impl SpawnAgentTool {
    pub fn new(
        agent_manager: Arc<AgentManager>,
        registry: Weak<ToolRegistry>,
        skills: Arc<SkillManager>,
        project_team: Arc<ProjectTeam>,
        trust: Arc<TrustStore>,
    ) -> Self {
        Self {
            agent_manager,
            registry,
            skills,
            project_team,
            trust,
        }
    }
}

#[async_trait]
impl Tool for SpawnAgentTool {
    fn name(&self) -> &str {
        "spawn_agents"
    }

    fn description(&self) -> &str {
        "Main creates global teammates. A ready assigned Project PM can create specialists for its Project by supplying a role; they are saved as Markdown templates and become available for delegation. Use this when no existing agent fits the specialized need."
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
                    "description": "Specialist role; required when a Project PM creates a Project specialist"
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
        let (name, description, system_prompt, role) = match actor {
            TeamActor::Main => {
                if requested_role.is_some() {
                    return Err(AppError::Validation(
                        "role is only used when creating a Project specialist".into(),
                    ));
                }
                let normalized = crate::team_ops::normalize_agent_name(name);
                if self.project_team.owner_of(&normalized).await?.is_some()
                    || self
                        .project_team
                        .project_of_pm(&normalized)
                        .await?
                        .is_some()
                {
                    return Err(AppError::Conflict(format!(
                        "agent identity {normalized} is assigned to a Project team"
                    )));
                }
                (
                    name.to_owned(),
                    description.to_owned(),
                    system_prompt.to_owned(),
                    None,
                )
            }
            TeamActor::ProjectPm(pm) => {
                let role = requested_role
                    .as_deref()
                    .filter(|role| !role.trim().is_empty())
                    .ok_or_else(|| {
                        AppError::Validation("role is required for Project specialists".into())
                    })?;
                let project_name = self.project_team.project_name(&pm.project_id).await?;
                let short_id = pm_agent_id(&pm.project_id)?
                    .strip_prefix("pm-")
                    .unwrap_or(&pm.agent_id)
                    .to_owned();
                let requested_name = crate::team_ops::normalize_agent_name(name);
                if requested_name.is_empty() {
                    return Err(AppError::Validation("agent name is required".into()));
                }
                let project_agent_name = format!("proj-{short_id}-{requested_name}");
                let scoped_description =
                    format!("{} (Project specialist: {role})", description.trim());
                let scoped_prompt = format!(
                    "Project role: {role}\nProject: {project_name} ({})\nManager: {}\n\n{}",
                    pm.project_id,
                    pm.agent_id,
                    system_prompt.trim()
                );
                (
                    project_agent_name,
                    scoped_description,
                    scoped_prompt,
                    Some(pm),
                )
            }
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
        match role.as_ref() {
            Some(_) => validate_project_specialist_capabilities(
                &registry,
                &self.skills,
                resolved_tools,
                skills.as_deref(),
            )?,
            None => {
                validate_capabilities(&registry, &self.skills, resolved_tools, skills.as_deref())?
            }
        }
        let (create, display_name, membership) = if let Some(pm) = role.as_ref() {
            let existing_owner = self.project_team.owner_of(&name).await?;
            let recover = match existing_owner {
                Some(owner)
                    if owner.project_id == pm.project_id
                        && owner.role == "specialist"
                        && owner.manager_agent_id.as_deref() == Some(pm.agent_id.as_str())
                        && self.agent_manager.get(&name).is_none() =>
                {
                    true
                }
                Some(_) => {
                    return Err(AppError::Conflict(format!(
                        "agent identity {name} is owned by another team"
                    )));
                }
                None if self.agent_manager.get(&name).is_some() => {
                    return Err(AppError::Conflict(format!(
                        "an agent with id {name:?} already exists"
                    )));
                }
                None => false,
            };
            if !recover {
                self.project_team
                    .register_specialist(&pm.project_id, &pm.agent_id, &name)
                    .await?;
            }
            let display_name = args["name"].as_str().unwrap_or(&name).trim().to_owned();
            (
                !recover,
                Some(display_name),
                Some(json!({
                    "role": "specialist",
                    "specialty": requested_role,
                    "projectId": pm.project_id,
                    "managerAgentId": pm.agent_id
                })),
            )
        } else {
            (true, None, None)
        };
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
                create,
                temperament: Some(temperament),
                model_tier,
                ..Default::default()
            },
        )?;
        if create {
            self.trust.mark_new(&name).await?;
        }
        Ok(json!({"status": "created", "agent": template, "displayName": display_name, "membership": membership}).to_string())
    }
}
