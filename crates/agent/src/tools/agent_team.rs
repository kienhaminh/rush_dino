use std::sync::{Arc, Weak};

use async_trait::async_trait;
use rushdino_common::{AppError, Result};
use rushdino_providers::{ModelTier, Provider};
use serde_json::{json, Value};

use crate::{
    agent_manager::AgentManager,
    project_scope::{self, ProjectScope},
    project_team::{ProjectMember, ProjectTeam},
    safety::{ItemKind, Safety},
    skill_manager::SkillManager,
    team_ops::normalize_agent_name,
    tool_registry::{Tool, ToolRegistry},
    tools::bash::current_tool_execution_context,
};

pub const MAIN_ONLY_TOOLS: &[&str] = &["spawn_agents", "agent_team", "agent_delete", "project"];
pub const PROJECT_TEAM_BLOCKED_TOOLS: &[&str] = &[
    "session_send",
    "session_manage",
    "conversation_history",
    "cron_manage",
];

#[derive(Debug, Clone)]
pub enum TeamActor {
    Main,
    ProjectPm(ProjectMember),
}

pub fn require_main_agent() -> Result<()> {
    let context = current_tool_execution_context().ok_or_else(|| {
        AppError::Validation("team management requires a trusted main-agent context".into())
    })?;
    if context.actor_id != "main" || context.delegation_depth != 0 {
        return Err(AppError::Validation(
            "only the main agent can manage teammates".into(),
        ));
    }
    Ok(())
}

pub fn validate_capabilities(
    registry: &ToolRegistry,
    skills: &SkillManager,
    tools: Option<&str>,
    configured_skills: Option<&str>,
) -> Result<()> {
    validate_capabilities_with(registry, skills, tools, configured_skills, &[], false)
}

pub fn validate_project_pm_capabilities(
    registry: &ToolRegistry,
    skills: &SkillManager,
    tools: Option<&str>,
    configured_skills: Option<&str>,
) -> Result<()> {
    validate_capabilities_with(
        registry,
        skills,
        tools,
        configured_skills,
        &["spawn_agents", "agent_team"],
        true,
    )
}

pub fn validate_project_specialist_capabilities(
    registry: &ToolRegistry,
    skills: &SkillManager,
    tools: Option<&str>,
    configured_skills: Option<&str>,
) -> Result<()> {
    validate_capabilities_with(registry, skills, tools, configured_skills, &[], true)
}

fn validate_capabilities_with(
    registry: &ToolRegistry,
    skills: &SkillManager,
    tools: Option<&str>,
    configured_skills: Option<&str>,
    allowed_management_tools: &[&str],
    project_scoped: bool,
) -> Result<()> {
    if project_scoped && tools.is_none_or(|tools| tools.trim().is_empty()) {
        return Err(AppError::Validation(
            "Project agents must have an explicit bounded tool list".into(),
        ));
    }
    for name in tools
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        if (MAIN_ONLY_TOOLS.contains(&name) && !allowed_management_tools.contains(&name))
            || (project_scoped && PROJECT_TEAM_BLOCKED_TOOLS.contains(&name))
            || (name != "tool_search" && registry.get(name).is_none())
            || registry.is_disabled(name)
        {
            return Err(AppError::Validation(format!(
                "tool is unavailable to teammates: {name}"
            )));
        }
    }
    for name in configured_skills
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        if skills.is_disabled(name) || skills.load(name).is_err() {
            return Err(AppError::Validation(format!(
                "skill is unavailable: {name}"
            )));
        }
    }
    Ok(())
}

pub async fn authorize_team_actor(project_team: &ProjectTeam) -> Result<TeamActor> {
    let context = current_tool_execution_context().ok_or_else(|| {
        AppError::Validation("team management requires a trusted agent context".into())
    })?;
    if context.actor_id == "main" && context.delegation_depth == 0 {
        return Ok(TeamActor::Main);
    }
    let Some(ProjectScope::Project(project_id)) = project_scope::current() else {
        return Err(AppError::Validation(
            "Project team management requires a Project scope".into(),
        ));
    };
    if context.delegation_depth != 0 {
        return Err(AppError::Validation(
            "only the assigned Project PM can manage Project specialists".into(),
        ));
    }
    let member = project_team
        .owner_of(&context.actor_id)
        .await?
        .filter(|member| {
            member.project_id == project_id
                && member.agent_id == context.actor_id
                && member.role == "pm"
                && member.manager_agent_id.is_none()
        })
        .ok_or_else(|| {
            AppError::Validation(
                "only the assigned Project PM can manage Project specialists".into(),
            )
        })?;
    let pm = project_team
        .pm(&project_id)
        .await?
        .ok_or_else(|| AppError::Validation("Project has no assigned PM".into()))?;
    if pm.agent_id != context.actor_id || pm.state != "ready" {
        return Err(AppError::Validation(
            "only a ready assigned Project PM can manage specialists".into(),
        ));
    }
    Ok(TeamActor::ProjectPm(member))
}

pub struct AgentTeamTool {
    manager: Arc<AgentManager>,
    registry: Weak<ToolRegistry>,
    skills: Arc<SkillManager>,
    safety: Arc<Safety>,
    project_team: Arc<ProjectTeam>,
    provider: Option<Arc<Provider>>,
}

impl AgentTeamTool {
    pub fn new(
        manager: Arc<AgentManager>,
        registry: Weak<ToolRegistry>,
        skills: Arc<SkillManager>,
        safety: Arc<Safety>,
        project_team: Arc<ProjectTeam>,
    ) -> Self {
        Self {
            manager,
            registry,
            skills,
            safety,
            project_team,
            provider: None,
        }
    }

    /// The active provider, so model choices are validated and reported against its catalog.
    pub fn with_provider(mut self, provider: Arc<Provider>) -> Self {
        self.provider = Some(provider);
        self
    }

    fn model_choice(&self, agent: &crate::agent_manager::AgentTemplate) -> Value {
        self.run_provider()
            .as_ref()
            .map(|provider| json!(crate::model_choice::resolve_agent_model(agent, provider)))
            .unwrap_or(Value::Null)
    }

    fn run_provider(&self) -> Option<Arc<Provider>> {
        crate::model_choice::current_provider().or_else(|| self.provider.clone())
    }
}

#[async_trait]
impl Tool for AgentTeamTool {
    fn name(&self) -> &str {
        "agent_team"
    }
    fn description(&self) -> &str {
        "Main manages global teammates. An assigned Project PM can list, inspect, update, and resume only its Project specialists. Changes persist on disk; instructions in an existing conversation apply after its epoch refresh. Main creates teammates with spawn_agents and deletes them with agent_delete. list takes only action; get/resume require name; update requires name and at least one changed field."
    }
    fn parameters(&self) -> Value {
        let mut update = json!({"type":"object","properties":{
            "action":{"type":"string","enum":["update"]},
            "name":{"type":"string","minLength":1,"description":"Existing teammate name"},
            "description":{"type":"string","minLength":1,"description":"Nonempty, single-line description"},
            "system_prompt":{"type":"string","minLength":1,"description":"Nonempty full instructions; applies after conversation epoch refresh"},
            "tools":{"type":"string","description":"Comma-separated names from list.available_tools; Project PMs and specialists need an explicit bounded list"},
            "skills":{"type":"string","description":"Comma-separated names from list.available_skills; empty string clears skills"},
            "icon":{"type":["string","null"],"description":"Single-line emoji; null clears"},
            "model":{"type":["string","null"],"description":"Pin an exact model of the active provider; it is checked against the provider's catalog and wins over model_tier. Prefer model_tier; null removes the pin"},
            "model_tier":{"type":["string","null"],"enum":["fast","balanced","deep",null],"description":"How much capability the work needs: fast (simple, high-volume), balanced (ordinary), deep (deep reasoning, complex coding). It resolves to a model of the active provider when a turn starts. null inherits the profile's default model"},
            "color":{"type":["string","null"],"description":"Single-line color; null clears"},
            "claim_tags":{"type":["string","null"],"description":"Single-line claim tags; null clears"},
            "temperament":{"type":"string","description":"Assign a personality only to a member that has none (an older member): one primary trait, optionally followed by a secondary trait after a comma. It never changes afterwards; to give the work a different personality, remove the member with agent_delete and create a new one with spawn_agents"},
            "inbox_enabled":{"type":"boolean","description":"Whether this teammate receives inbox work"}
        },"required":["action","name"],"minProperties":3,"additionalProperties":false});
        update["description"] = json!(
            "Update requires name and at least one changed field. Omitted fields are preserved."
        );
        let named = |action: &str, description: &str| {
            json!({
                "type":"object", "description":description,
                "properties":{"action":{"type":"string","enum":[action]},"name":{"type":"string","minLength":1,"description":"Existing teammate name"}},
                "required":["action","name"],"additionalProperties":false
            })
        };
        let mut properties = update["properties"].clone();
        properties["action"] = json!({"type":"string","enum":["list","get","update","resume"]});
        json!({"type":"object","properties":properties,"required":["action"],"additionalProperties":false,"oneOf":[
            {"type":"object","description":"List members and available capabilities; no other fields","properties":{"action":{"type":"string","enum":["list"]}},"required":["action"],"additionalProperties":false},
            named("get", "Get full instructions and health for one member"),
            update,
            named("resume", "Clear one member's automatic pause")
        ]})
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let actor = authorize_team_actor(&self.project_team).await?;
        let object = args
            .as_object()
            .ok_or_else(|| AppError::Validation("arguments must be an object".into()))?;
        let action = args["action"].as_str().ok_or_else(|| {
            AppError::Validation("action is required: list, get, update, or resume".into())
        })?;
        if action == "delete" {
            return Err(AppError::Validation("use agent_delete with {\"name\":\"teammate-name\"} to delete a member and its workspace".into()));
        }
        let schema = self.parameters();
        let branch = schema["oneOf"]
            .as_array()
            .unwrap()
            .iter()
            .find(|branch| branch["properties"]["action"]["enum"][0] == action)
            .ok_or_else(|| {
                AppError::Validation("action must be list, get, update, or resume".into())
            })?;
        let allowed = branch["properties"].as_object().unwrap();
        for key in object.keys() {
            if !allowed.contains_key(key) {
                return Err(AppError::Validation(format!(
                    "{key} is not allowed for action {action}; allowed fields: {}",
                    allowed.keys().cloned().collect::<Vec<_>>().join(", ")
                )));
            }
        }
        if action == "update" && object.len() < 3 {
            return Err(AppError::Validation("update requires name and at least one changed field, such as description, system_prompt, tools, or skills".into()));
        }
        if action != "list"
            && args["name"]
                .as_str()
                .is_none_or(|name| normalize_agent_name(name).is_empty())
        {
            return Err(AppError::Validation(format!(
                "{action} requires a nonempty teammate name"
            )));
        }
        let registry = self
            .registry
            .upgrade()
            .ok_or_else(|| AppError::Agent("tool registry unavailable".into()))?;
        if action == "list" {
            let project_scoped = matches!(&actor, TeamActor::ProjectPm(_));
            let mut members = match &actor {
                TeamActor::Main => self.manager.list(),
                TeamActor::ProjectPm(pm) => {
                    let members = self.project_team.members(&pm.project_id).await?;
                    members
                        .into_iter()
                        .filter(|member| {
                            member.role == "specialist"
                                && member.manager_agent_id.as_deref() == Some(pm.agent_id.as_str())
                        })
                        .filter_map(|member| self.manager.get(&member.agent_id))
                        .collect()
                }
            };
            let agents = &mut members;
            agents.sort_by(|a, b| a.name.cmp(&b.name));
            let mut available_tools: Vec<_> = registry
                .definitions()
                .into_iter()
                .filter(|tool| {
                    !MAIN_ONLY_TOOLS.contains(&tool.name.as_str())
                        && (!project_scoped
                            || !PROJECT_TEAM_BLOCKED_TOOLS.contains(&tool.name.as_str()))
                        && !registry.is_disabled(&tool.name)
                })
                .map(|tool| tool.name)
                .collect();
            available_tools.push("tool_search".to_owned());
            available_tools.retain(|name| !registry.is_disabled(name));
            available_tools.sort();
            available_tools.dedup();
            let mut available_skills: Vec<_> = self
                .skills
                .list()?
                .into_iter()
                .filter(|skill| !self.skills.is_disabled(&skill.name))
                .map(|skill| skill.name)
                .collect();
            available_skills.sort();
            let (project, next_actions) = match &actor {
                TeamActor::Main => (
                    None,
                    json!({"inspect":"agent_team: action=get, name=<member>","create":"spawn_agents","delete":"agent_delete: name=<member>"}),
                ),
                TeamActor::ProjectPm(pm) => (
                    Some(json!({
                        "projectId": pm.project_id,
                        "managerAgentId": pm.agent_id,
                        "role": "pm"
                    })),
                    json!({"inspect":"agent_team: action=get, name=<specialist>","create":"spawn_agents"}),
                ),
            };
            let agents: Vec<Value> = agents
                .iter()
                .map(|agent| {
                    let mut value = serde_json::to_value(agent).unwrap_or(Value::Null);
                    if let Some(object) = value.as_object_mut() {
                        object.insert("model_choice".into(), self.model_choice(agent));
                    }
                    value
                })
                .collect();
            let model_tiers = self.run_provider().map(|provider| {
                ModelTier::ALL
                    .into_iter()
                    .map(|tier| (tier.as_str().to_owned(), json!(provider.resolve_tier(tier))))
                    .collect::<serde_json::Map<_, _>>()
            });
            return Ok(json!({"agents":agents,"model_tiers":model_tiers,"project":project,"available_tools":available_tools,"available_skills":available_skills,"next_actions":next_actions}).to_string());
        }
        let name = normalize_agent_name(
            args["name"]
                .as_str()
                .ok_or_else(|| AppError::Validation("name is required".into()))?,
        );
        let owner = self.authorize_target(&actor, &name).await?;
        let mut agent = self
            .manager
            .get(&name)
            .ok_or_else(|| AppError::NotFound(format!("unknown agent: {name}")))?;
        match action {
            "get" => {
                let mut next_actions = json!({
                    "update":{"tool":"agent_team","action":"update","name":name,"instruction":"Include at least one changed field; omit fields to preserve them"},
                    "resume":{"tool":"agent_team","action":"resume","name":name}
                });
                if matches!(actor, TeamActor::Main) {
                    next_actions["delete"] = json!({"tool":"agent_delete","name":name});
                }
                Ok(json!({"agent":agent,"model_choice":self.model_choice(&agent),"membership":owner,"health":self.safety.auto_pause.health(ItemKind::Agent, &name).await?,"next_actions":next_actions}).to_string())
            }
            "update" => {
                for (key, target) in [
                    ("description", &mut agent.description),
                    ("system_prompt", &mut agent.system_prompt),
                ] {
                    if let Some(value) = object.get(key) {
                        let text = value
                            .as_str()
                            .filter(|text| !text.trim().is_empty())
                            .ok_or_else(|| {
                                AppError::Validation(format!("{key} must be a nonempty string"))
                            })?;
                        if key == "description" && text.contains(['\n', '\r']) {
                            return Err(AppError::Validation(
                                "description must be a single-line string".into(),
                            ));
                        }
                        *target = text.trim().to_owned();
                    }
                }
                for (key, target) in [
                    ("tools", &mut agent.tools),
                    ("skills", &mut agent.skills),
                    ("icon", &mut agent.icon),
                    ("model", &mut agent.model),
                    ("color", &mut agent.color),
                    ("claim_tags", &mut agent.claim_tags),
                ] {
                    if let Some(value) = object.get(key) {
                        *target = match value {
                            Value::String(text) if !text.contains(['\n', '\r']) => {
                                Some(text.trim().to_owned())
                            }
                            Value::Null if !matches!(key, "tools" | "skills") => None,
                            _ => {
                                return Err(AppError::Validation(format!(
                                    "{key} must be a single-line string"
                                )));
                            }
                        };
                    }
                }
                if let (Some(provider), Some(Value::String(pinned))) =
                    (self.run_provider(), object.get("model"))
                {
                    provider
                        .check_pinned_model(pinned)
                        .map_err(AppError::Validation)?;
                }
                if let Some(value) = object.get("model_tier") {
                    agent.model_tier = match value {
                        Value::Null => None,
                        Value::String(text) => Some(crate::team_ops::validate_model_tier(text)?),
                        _ => {
                            return Err(AppError::Validation(
                                "model_tier must be fast, balanced, deep, or null".into(),
                            ));
                        }
                    };
                }
                if let Some(value) = object.get("temperament") {
                    let text = value.as_str().ok_or_else(|| {
                        AppError::Validation("temperament must be a single-line string".into())
                    })?;
                    agent.temperament = Some(crate::team_ops::assign_temperament(
                        &name,
                        agent.temperament.as_deref(),
                        text,
                    )?);
                }
                if let Some(value) = object.get("inbox_enabled") {
                    agent.inbox_enabled = value.as_bool().ok_or_else(|| {
                        AppError::Validation("inbox_enabled must be a boolean".into())
                    })?;
                }
                self.validate_target_capabilities(owner.as_ref(), &registry, &agent)?;
                self.manager.save(&agent)?;
                let saved = self.manager.get(&name);
                let choice = saved
                    .as_ref()
                    .map(|agent| self.model_choice(agent))
                    .unwrap_or(Value::Null);
                Ok(json!({"status":"updated","agent":saved,"model_choice":choice}).to_string())
            }
            "resume" => {
                self.safety.auto_pause.reset(ItemKind::Agent, &name).await?;
                Ok(json!({"status":"resumed","agent":agent,"health":self.safety.auto_pause.health(ItemKind::Agent, &name).await?}).to_string())
            }
            _ => Err(AppError::Validation(format!("unknown action: {action}"))),
        }
    }
}

impl AgentTeamTool {
    async fn authorize_target(
        &self,
        actor: &TeamActor,
        name: &str,
    ) -> Result<Option<ProjectMember>> {
        let owner = self.project_team.owner_of(name).await?;
        if let TeamActor::ProjectPm(pm) = actor {
            let Some(owner) = owner.as_ref() else {
                return Err(AppError::Validation(
                    "Project PMs may only manage their assigned specialists".into(),
                ));
            };
            if owner.project_id != pm.project_id
                || owner.role != "specialist"
                || owner.manager_agent_id.as_deref() != Some(pm.agent_id.as_str())
            {
                return Err(AppError::Validation(
                    "Project PMs may only manage their assigned specialists".into(),
                ));
            }
        }
        Ok(owner)
    }

    fn validate_target_capabilities(
        &self,
        owner: Option<&ProjectMember>,
        registry: &ToolRegistry,
        agent: &crate::agent_manager::AgentTemplate,
    ) -> Result<()> {
        match owner.map(|member| member.role.as_str()) {
            Some("pm") => validate_project_pm_capabilities(
                registry,
                &self.skills,
                agent.tools.as_deref(),
                agent.skills.as_deref(),
            ),
            Some("specialist") => validate_project_specialist_capabilities(
                registry,
                &self.skills,
                agent.tools.as_deref(),
                agent.skills.as_deref(),
            ),
            _ => validate_capabilities(
                registry,
                &self.skills,
                agent.tools.as_deref(),
                agent.skills.as_deref(),
            ),
        }
    }
}
