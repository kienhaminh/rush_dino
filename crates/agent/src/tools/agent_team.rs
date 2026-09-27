use std::sync::{Arc, Weak};

use async_trait::async_trait;
use rushdino_common::{AppError, Result};
use serde_json::{json, Value};

use crate::{
    agent_manager::AgentManager,
    safety::{ItemKind, Safety},
    skill_manager::SkillManager,
    team_ops::normalize_agent_name,
    tool_registry::{Tool, ToolRegistry},
    tools::bash::current_tool_execution_context,
};

pub const MAIN_ONLY_TOOLS: &[&str] = &["spawn_agents", "agent_team", "agent_delete"];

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
    for name in tools
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        if MAIN_ONLY_TOOLS.contains(&name)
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

pub struct AgentTeamTool {
    manager: Arc<AgentManager>,
    registry: Weak<ToolRegistry>,
    skills: Arc<SkillManager>,
    safety: Arc<Safety>,
}

impl AgentTeamTool {
    pub fn new(
        manager: Arc<AgentManager>,
        registry: Weak<ToolRegistry>,
        skills: Arc<SkillManager>,
        safety: Arc<Safety>,
    ) -> Self {
        Self {
            manager,
            registry,
            skills,
            safety,
        }
    }
}

#[async_trait]
impl Tool for AgentTeamTool {
    fn name(&self) -> &str {
        "agent_team"
    }
    fn description(&self) -> &str {
        "Main-agent team management. Changes persist on disk; agent instructions in an existing conversation apply after its epoch refresh. List teammates and available capabilities, get full instructions and health, update a teammate's instructions/tools/skills/model, or resume an auto-paused teammate. Updates preserve omitted fields. Create teammates with spawn_agents. Delete teammates with agent_delete. list takes only action; get/resume require name; update requires name and at least one changed field."
    }
    fn parameters(&self) -> Value {
        let mut update = json!({"type":"object","properties":{
            "action":{"type":"string","enum":["update"]},
            "name":{"type":"string","minLength":1,"description":"Existing teammate name"},
            "description":{"type":"string","minLength":1,"description":"Nonempty, single-line description"},
            "system_prompt":{"type":"string","minLength":1,"description":"Nonempty full instructions; applies after conversation epoch refresh"},
            "tools":{"type":"string","description":"Comma-separated names from list.available_tools; empty string leaves only base tools"},
            "skills":{"type":"string","description":"Comma-separated names from list.available_skills; empty string clears skills"},
            "icon":{"type":["string","null"],"description":"Single-line emoji; null clears"},
            "model":{"type":["string","null"],"description":"Single-line model name; null uses the default"},
            "color":{"type":["string","null"],"description":"Single-line color; null clears"},
            "claim_tags":{"type":["string","null"],"description":"Single-line claim tags; null clears"},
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
        require_main_agent()?;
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
            let mut agents = self.manager.list();
            agents.sort_by(|a, b| a.name.cmp(&b.name));
            let mut available_tools: Vec<_> = registry
                .definitions()
                .into_iter()
                .filter(|tool| {
                    !MAIN_ONLY_TOOLS.contains(&tool.name.as_str())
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
            return Ok(json!({"agents":agents,"available_tools":available_tools,"available_skills":available_skills,"next_actions":{"inspect":"agent_team: action=get, name=<member>","create":"spawn_agents","delete":"agent_delete: name=<member>"}}).to_string());
        }
        let name = normalize_agent_name(
            args["name"]
                .as_str()
                .ok_or_else(|| AppError::Validation("name is required".into()))?,
        );
        let mut agent = self
            .manager
            .get(&name)
            .ok_or_else(|| AppError::NotFound(format!("unknown agent: {name}")))?;
        match action {
            "get" => Ok(json!({"agent":agent,"health":self.safety.auto_pause.health(ItemKind::Agent, &name).await?,"next_actions":{"update":{"tool":"agent_team","action":"update","name":name,"instruction":"Include at least one changed field; omit fields to preserve them"},"resume":{"tool":"agent_team","action":"resume","name":name},"delete":{"tool":"agent_delete","name":name}}}).to_string()),
            "update" => {
                for (key, target) in [("description", &mut agent.description), ("system_prompt", &mut agent.system_prompt)] {
                    if let Some(value) = object.get(key) {
                        let text = value.as_str().filter(|text| !text.trim().is_empty()).ok_or_else(|| AppError::Validation(format!("{key} must be a nonempty string")))?;
                        if key == "description" && text.contains(['\n','\r']) {
                            return Err(AppError::Validation("description must be a single-line string".into()));
                        }
                        *target = text.trim().to_owned();
                    }
                }
                for (key, target) in [("tools", &mut agent.tools), ("skills", &mut agent.skills), ("icon", &mut agent.icon), ("model", &mut agent.model), ("color", &mut agent.color), ("claim_tags", &mut agent.claim_tags)] {
                    if let Some(value) = object.get(key) {
                        *target = match value {
                            Value::String(text) if !text.contains(['\n','\r']) => Some(text.trim().to_owned()),
                            Value::Null if !matches!(key, "tools" | "skills") => None,
                            _ => return Err(AppError::Validation(format!("{key} must be a single-line string"))),
                        };
                    }
                }
                if let Some(value) = object.get("inbox_enabled") {
                    agent.inbox_enabled = value.as_bool().ok_or_else(|| AppError::Validation("inbox_enabled must be a boolean".into()))?;
                }
                validate_capabilities(&registry, &self.skills, agent.tools.as_deref(), agent.skills.as_deref())?;
                self.manager.save(&agent)?;
                Ok(json!({"status":"updated","agent":self.manager.get(&name)}).to_string())
            }
            "resume" => {
                self.safety.auto_pause.reset(ItemKind::Agent, &name).await?;
                Ok(json!({"status":"resumed","agent":agent,"health":self.safety.auto_pause.health(ItemKind::Agent, &name).await?}).to_string())
            }
            _ => Err(AppError::Validation(format!("unknown action: {action}"))),
        }
    }
}
