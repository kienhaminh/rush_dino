use std::{
    collections::HashSet,
    path::{Path as FsPath, PathBuf},
};

use serde::Serialize;

use rushdino_common::Result;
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
    pub project_assignments: Vec<serde_json::Value>,
    pub project_id: Option<String>,
    pub project_name: Option<String>,
    pub team_role: Option<String>,
    pub manager_agent_id: Option<String>,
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
        model_tier: agent.model_tier,
        model: agent.model,
        resolved_model: None,
        model_source: None,
        project_assignments: Vec::new(),
        project_id: None,
        project_name: None,
        team_role: None,
        manager_agent_id: None,
        health: Default::default(),
    }
}

pub(crate) async fn project_owner(
    agent: &mut AgentListItem,
    pool: &sqlx::SqlitePool,
) -> Result<()> {
    let assignments: Vec<(String,String,String,Option<String>,String)> = sqlx::query_as(
        "SELECT m.project_id,p.name,m.role,m.manager_agent_id,m.session_id FROM project_team_members m JOIN projects p ON p.id=m.project_id WHERE m.agent_id=? ORDER BY p.name,p.id")
        .bind(&agent.id).fetch_all(pool).await?;
    agent.team_role = assignments
        .iter()
        .any(|(_, _, role, _, _)| role == "pm")
        .then(|| "pm".to_owned());
    agent.project_assignments = assignments.into_iter().map(|(id,name,role,manager,session)|
        serde_json::json!({"projectId":id,"projectName":name,"role":role,"managerAgentId":manager,"sessionId":session})).collect();
    Ok(())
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
