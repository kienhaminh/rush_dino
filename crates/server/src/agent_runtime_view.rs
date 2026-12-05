use std::collections::{HashMap, HashSet};

use serde::Serialize;

use rushdino_agent::{AgentEngine, AgentTemplate, ToolCategory};
use rushdino_common::Result;

use crate::agent_workspace_service::{is_built_in_skill_name, parse_configured_ids};

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentToolRecord {
    pub id: String,
    pub label: String,
    pub description: String,
    pub enabled: bool,
    pub source: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentToolSection {
    pub id: String,
    pub label: String,
    pub tools: Vec<AgentToolRecord>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSkillRecord {
    pub name: String,
    pub description: String,
    pub group: String,
    pub source: String,
    pub enabled: bool,
}

/// The tools the bot runs with, grouped into sections.
pub(crate) async fn tool_sections(
    engine: &AgentEngine,
    agent: &AgentTemplate,
) -> Result<Vec<AgentToolSection>> {
    let allowed_tool_ids = parse_configured_ids(agent.tools.as_deref());
    let allowed_tool_refs = allowed_tool_ids
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>();
    let context = engine.session_ctx().for_teammate(&allowed_tool_refs);
    let active_tool_ids = context
        .active_definitions()
        .into_iter()
        .map(|definition| definition.name)
        .collect::<HashSet<_>>();
    let runtime_tools = engine
        .tool_registry
        .all_registered_tools()
        .into_iter()
        .map(|tool| {
            let meta = tool.metadata();
            let id = tool.name().to_owned();
            let record = AgentToolRecord {
                enabled: active_tool_ids.contains(&id) && !engine.tool_registry.is_disabled(&id),
                source: meta.source.source_label().to_owned(),
                label: id.clone(),
                id,
                description: tool.description().to_owned(),
            };
            (meta.category, record)
        })
        .collect::<Vec<_>>();
    Ok(build_runtime_tool_sections(
        runtime_tools,
        agent.tools.as_deref(),
    ))
}

/// The skills configured on `agent`, sorted by name.
pub(crate) fn skills(engine: &AgentEngine, agent: &AgentTemplate) -> Vec<AgentSkillRecord> {
    let mut skills: Vec<AgentSkillRecord> = build_runtime_skills(
        engine
            .list_skills()
            .unwrap_or_default()
            .into_iter()
            .map(|skill| {
                let space_owner = engine.skill_manager().space_owner(&skill.name);
                let built_in = is_built_in_skill_name(&skill.name) || space_owner.is_some();
                AgentSkillRecord {
                    name: skill.name,
                    description: skill.description,
                    group: if space_owner.is_some() {
                        "space".to_owned()
                    } else if built_in {
                        "built-in".to_owned()
                    } else {
                        "workspace".to_owned()
                    },
                    source: if let Some(owner) = space_owner {
                        format!("space:{owner}")
                    } else if built_in {
                        "builtin".to_owned()
                    } else {
                        "workspace".to_owned()
                    },
                    enabled: true,
                }
            })
            .collect(),
        agent.skills.as_deref(),
    );
    skills.sort_by(|a, b| a.name.cmp(&b.name));
    skills
}

/// Group categorized tool records into ordered sections.
fn build_tool_sections(tools: Vec<(ToolCategory, AgentToolRecord)>) -> Vec<AgentToolSection> {
    let mut buckets: HashMap<ToolCategory, Vec<AgentToolRecord>> = HashMap::new();

    for (category, tool) in tools {
        buckets.entry(category).or_default().push(tool);
    }

    ToolCategory::ALL_SECTIONS
        .iter()
        .filter_map(|category| {
            buckets.remove(category).map(|tools| AgentToolSection {
                id: category.section_id().to_owned(),
                label: category.section_label().to_owned(),
                tools,
            })
        })
        .collect()
}

fn build_runtime_tool_sections(
    registered_tools: Vec<(ToolCategory, AgentToolRecord)>,
    configured_tools: Option<&str>,
) -> Vec<AgentToolSection> {
    let configured_ids = parse_configured_ids(configured_tools);
    let mut registered_by_id = HashMap::new();
    for (category, tool) in registered_tools {
        registered_by_id
            .entry(tool.id.clone())
            .or_insert((category, tool));
    }

    for tool_id in configured_ids {
        registered_by_id.entry(tool_id.clone()).or_insert_with(|| {
            (
                ToolCategory::Registered,
                AgentToolRecord {
                    id: tool_id.clone(),
                    label: tool_id,
                    description:
                        "Configured on this agent but not currently registered in runtime."
                            .to_owned(),
                    enabled: false,
                    source: "configured".to_owned(),
                },
            )
        });
    }

    let mut tools = registered_by_id.into_values().collect::<Vec<_>>();
    tools.sort_by(|a, b| a.1.id.cmp(&b.1.id));
    build_tool_sections(tools)
}

fn build_runtime_skills(
    available_skills: Vec<AgentSkillRecord>,
    configured_skills: Option<&str>,
) -> Vec<AgentSkillRecord> {
    let configured_names = parse_configured_ids(configured_skills);
    if configured_names.is_empty() {
        return Vec::new();
    }

    let skills_by_name = available_skills
        .into_iter()
        .map(|skill| (skill.name.clone(), skill))
        .collect::<HashMap<_, _>>();

    configured_names
        .into_iter()
        .map(|skill_name| {
            skills_by_name
                .get(&skill_name)
                .cloned()
                .unwrap_or(AgentSkillRecord {
                    name: skill_name,
                    description:
                        "Configured on this agent but not currently available in the runtime."
                            .to_owned(),
                    group: "configured".to_owned(),
                    source: "configured".to_owned(),
                    enabled: true,
                })
        })
        .collect()
}
