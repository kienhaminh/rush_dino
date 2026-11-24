use std::{
    collections::HashSet,
    path::{Path as FsPath, PathBuf},
};

use serde::Serialize;

use rushdino_security::policy::types::SandboxPolicy;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentListItem {
    pub id: String,
    pub name: String,
    pub emoji: String,
    pub workspace: String,
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sandbox_policy: Option<SandboxPolicy>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<String>,
    pub inbox_enabled: bool,
    pub data_capable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claim_tags: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperament: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owns: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anti_jobs: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oversight: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proof_requirements: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub space_owner: Option<String>,
    /// The capability tier chosen for this agent: fast, balanced or deep.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_tier: Option<String>,
    /// An exact model name pinned on this agent, which wins over the tier.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The model the next turn runs on, and whether it is `pinned`, from the `tier` or the `default`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_source: Option<&'static str>,
    pub mood: rushdino_agent::AgentMood,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_task: Option<String>,
    pub pending_inbox_count: usize,
    #[serde(flatten)]
    pub health: rushdino_agent::safety::ItemHealth,
}

pub(crate) fn agent_workspace(agents_dir: &FsPath, agent_id: &str) -> String {
    agent_definition_path(agents_dir, agent_id)
        .display()
        .to_string()
}

pub(crate) fn agent_to_list_item(
    agent: rushdino_agent::AgentTemplate,
    workspace: String,
) -> AgentListItem {
    let data_capable = rushdino_agent::teammate_is_data_capable(&agent);
    AgentListItem {
        id: agent.name.clone(),
        name: humanize_agent_name(&agent.name),
        emoji: agent.icon.unwrap_or_else(|| "🤖".to_owned()),
        workspace,
        description: agent.description,
        sandbox_policy: agent.sandbox_policy,
        tools: agent.tools,
        inbox_enabled: agent.inbox_enabled,
        data_capable,
        claim_tags: agent.claim_tags,
        temperament: agent.temperament,
        owns: agent.owns,
        anti_jobs: agent.anti_jobs,
        oversight: agent.oversight.map(|level| level.as_str().to_owned()),
        proof_requirements: agent.proof_requirements,
        space_owner: agent.space_owner,
        model_tier: agent.model_tier,
        model: agent.model,
        resolved_model: None,
        model_source: None,
        mood: rushdino_agent::AgentMood::Idle,
        active_task: None,
        pending_inbox_count: 0,
        health: Default::default(),
    }
}

pub(crate) fn humanize_agent_name(raw: &str) -> String {
    raw.split('-')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => {
                    let mut title = first.to_uppercase().to_string();
                    title.push_str(chars.as_str());
                    title
                }
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn parse_configured_ids(configured: Option<&str>) -> Vec<String> {
    let mut seen = HashSet::new();
    configured
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|tool| !tool.is_empty())
        .filter_map(|tool| {
            if seen.insert(tool.to_owned()) {
                Some(tool.to_owned())
            } else {
                None
            }
        })
        .collect()
}

pub(super) fn agent_definition_path(agents_dir: &FsPath, agent_id: &str) -> PathBuf {
    let md_path = agents_dir.join(format!("{agent_id}.md"));
    if md_path.exists() {
        return md_path;
    }

    let toml_path = agents_dir.join(format!("{agent_id}.toml"));
    if toml_path.exists() {
        return toml_path;
    }

    md_path
}
