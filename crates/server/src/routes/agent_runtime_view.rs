use std::collections::{HashMap, HashSet};

use serde::Serialize;

use rushdino_agent::{AgentEngine, AgentTemplate};
use rushdino_common::Result;

use super::{agent_view::parse_configured_ids, skills::is_built_in_skill_name};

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

/// The tools agent `id` runs with in its team role, grouped into sections.
pub(super) async fn tool_sections(
    engine: &AgentEngine,
    id: &str,
    agent: &AgentTemplate,
) -> Result<Vec<AgentToolSection>> {
    let allowed_tool_ids = parse_runtime_tool_ids(agent.tools.as_deref());
    let allowed_tool_refs = allowed_tool_ids
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>();
    let member = engine.project_team.owner_of(id).await?;
    let teammate_context = match member.as_ref().map(|member| member.role.as_str()) {
        Some("pm") => engine.session_ctx().for_project_pm(&allowed_tool_refs),
        Some(_) => engine
            .session_ctx()
            .for_project_specialist(&allowed_tool_refs),
        None => engine.session_ctx().for_teammate(&allowed_tool_refs),
    };
    let teammate_tool_ids = teammate_context
        .pool_tools()
        .iter()
        .map(|tool| tool.name().to_owned())
        .collect::<HashSet<_>>();
    let built_in_tool_ids = engine
        .tool_registry
        .names()
        .into_iter()
        .collect::<HashSet<_>>();
    let external_tool_ids = engine
        .tool_registry
        .external_tools()
        .iter()
        .map(|tool| tool.name().to_owned())
        .collect::<HashSet<_>>();
    let mut runtime_tools = engine
        .tool_registry
        .definitions()
        .into_iter()
        .map(|definition| {
            let id = definition.name;
            AgentToolRecord {
                enabled: teammate_tool_ids.contains(&id) && !engine.tool_registry.is_disabled(&id),
                source: if built_in_tool_ids.contains(&id) {
                    "core".to_owned()
                } else if external_tool_ids.contains(&id) {
                    "external".to_owned()
                } else {
                    "core".to_owned()
                },
                label: id.clone(),
                id,
                description: definition.description,
            }
        })
        .collect::<Vec<_>>();
    runtime_tools.retain(|tool| tool.id != "tool_search");
    runtime_tools.push(AgentToolRecord {
        id: "tool_search".to_owned(),
        label: "tool_search".to_owned(),
        description: "Find tools by exact name or English keywords describing a capability."
            .to_owned(),
        enabled: !engine.tool_registry.is_disabled("tool_search"),
        source: "runtime".to_owned(),
    });
    Ok(build_runtime_tool_sections(
        runtime_tools,
        agent.tools.as_deref(),
    ))
}

/// The skills configured on `agent`, sorted by name.
pub(super) fn skills(engine: &AgentEngine, agent: &AgentTemplate) -> Vec<AgentSkillRecord> {
    let mut skills: Vec<AgentSkillRecord> = build_runtime_skills(
        engine
            .list_skills()
            .unwrap_or_default()
            .into_iter()
            .map(|skill| {
                let built_in = is_built_in_skill_name(&skill.name);
                AgentSkillRecord {
                    name: skill.name,
                    description: skill.description,
                    group: if built_in {
                        "built-in".to_owned()
                    } else {
                        "workspace".to_owned()
                    },
                    source: if built_in {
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

/// Map tool IDs to stable section IDs shared with the desktop UI.
fn tool_section_id(tool_id: &str) -> &'static str {
    match tool_id {
        "read" | "write" | "edit" => "fs",
        "bash" => "runtime",
        "web_search" | "web_fetch" => "web",
        "memory_search" | "memory_write" | "knowledge_graph" | "library_search" | "spec" => {
            "memory"
        }
        "sessions_list" | "sessions_history" | "sessions_send" | "sessions_spawn"
        | "session_status" => "sessions",
        "delegate" | "spawn_agents" | "agent_team" | "agent_delete" => "agents",
        "list_skills" | "read_skill" | "create_skill" => "skills",
        "message" | "agent_inbox" => "messaging",
        "cron" | "plan" => "automation",
        _ => "registered",
    }
}

/// Group a flat list of tool records into ordered sections.
fn build_tool_sections(tools: Vec<AgentToolRecord>) -> Vec<AgentToolSection> {
    // Keep this order stable for the desktop UI and other API consumers.
    let section_order: &[(&str, &str)] = &[
        ("fs", "Files"),
        ("runtime", "Runtime"),
        ("web", "Web"),
        ("memory", "Memory"),
        ("sessions", "Sessions"),
        ("agents", "Agents"),
        ("skills", "Skills"),
        ("messaging", "Messaging"),
        ("automation", "Automation"),
        ("registered", "Registered"),
    ];

    let mut buckets: HashMap<&str, Vec<AgentToolRecord>> = HashMap::new();

    for tool in tools {
        let section = tool_section_id(&tool.id);
        buckets.entry(section).or_default().push(tool);
    }

    section_order
        .iter()
        .filter_map(|(id, label)| {
            buckets.remove(*id).map(|tools| AgentToolSection {
                id: (*id).to_owned(),
                label: (*label).to_owned(),
                tools,
            })
        })
        .collect()
}

fn build_runtime_tool_sections(
    registered_tools: Vec<AgentToolRecord>,
    configured_tools: Option<&str>,
) -> Vec<AgentToolSection> {
    let configured_ids = parse_runtime_tool_ids(configured_tools);
    let configured_id_set = configured_ids.iter().cloned().collect::<HashSet<_>>();
    let unrestricted = configured_tools.is_none();
    let mut registered_by_id = HashMap::new();
    for mut tool in registered_tools {
        tool.enabled &=
            unrestricted || configured_id_set.contains(&tool.id) || tool.id == "tool_search";
        registered_by_id.entry(tool.id.clone()).or_insert(tool);
    }

    for tool_id in configured_ids {
        registered_by_id
            .entry(tool_id.clone())
            .or_insert_with(|| AgentToolRecord {
                id: tool_id.clone(),
                label: tool_id,
                description: "Configured on this agent but not currently registered in runtime."
                    .to_owned(),
                enabled: false,
                source: "configured".to_owned(),
            });
    }

    let mut tools = registered_by_id.into_values().collect::<Vec<_>>();
    tools.sort_by(|a, b| a.id.cmp(&b.id));
    build_tool_sections(tools)
}

fn parse_configured_tool_ids(configured_tools: Option<&str>) -> Vec<String> {
    parse_configured_ids(configured_tools)
}

fn parse_runtime_tool_ids(configured_tools: Option<&str>) -> Vec<String> {
    let mut ids = parse_configured_tool_ids(configured_tools);
    if configured_tools.is_some() {
        for base_tool in ["delegate", "message"] {
            if !ids.iter().any(|id| id == base_tool) {
                ids.push(base_tool.to_owned());
            }
        }
    }
    ids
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

#[cfg(test)]
#[path = "agent_runtime_view_tests.rs"]
mod tests;
