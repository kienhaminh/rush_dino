//! Shared agent workspace, offline manager, skill, and view mapping helpers.

use std::{collections::HashSet, path::Path};

use serde::Serialize;

use rushdino_agent::{AgentManager, SkillManager};
use rushdino_common::{AppError, Result};
use rushdino_security::policy::types::SandboxPolicy;

use crate::state::AppState;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentListItem {
    pub id: String,
    pub name: String,
    pub emoji: String,
    pub workspace: String,
    pub description: String,
    pub system_prompt: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rules: Option<String>,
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
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar: Option<rushdino_agent::BotAvatarSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub space_owner: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub space_id: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub space_lead: bool,
    /// The capability tier chosen for this agent: fast, balanced or deep.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_tier: Option<String>,
    /// An optional provider profile id paired with a pinned model on this agent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
    /// An exact model name pinned on this agent, which wins over the tier.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Optional reasoning effort override configured on this agent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// The model the next turn runs on, and whether it is `pinned`, from the `tier` or the `default`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_source: Option<&'static str>,
    pub mood: rushdino_agent::AgentMood,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_task: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub activity: Option<rushdino_agent::AgentActivity>,
    pub pending_inbox_count: usize,
    pub pending_approval_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_completed_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_outcome: Option<rushdino_agent::AgentOutcome>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_outcome_at: Option<String>,
    #[serde(flatten)]
    pub health: rushdino_agent::safety::ItemHealth,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentFileRecord {
    pub name: String,
    pub path: String,
    pub size: String,
    pub updated_at: String,
    pub missing: bool,
    pub content: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentMemoryResponse {
    pub agent_id: String,
    pub content: String,
    /// Every saved version, newest first.
    pub versions: Vec<rushdino_agent::agent_task_memory::SeatNoteVersion>,
}

pub(crate) async fn offline_agent_manager(state: &AppState) -> Result<AgentManager> {
    let manager = AgentManager::with_pool(state.pool(), state.config().data_dir.join("agents"));
    manager.hydrate().await?;
    if let Some(spaces) = state.runtime.spaces() {
        manager.set_space_teammates(spaces.active_teammates());
    }
    Ok(manager)
}

pub(crate) fn offline_skill_manager(state: &AppState) -> SkillManager {
    let config = state.config();
    let manager = SkillManager::new(config.data_dir.join("skills"))
        .with_disabled(config.capabilities.disabled_skills.clone());
    if let Some(spaces) = state.runtime.spaces() {
        manager.set_space_skills(spaces.active_skills());
    }
    manager
}

/// Skills RushDino ships; not editable or deletable via the API.
pub(crate) fn is_built_in_skill_name(name: &str) -> bool {
    rushdino_common::skills::is_bundled(name)
}

pub(crate) fn agent_workspace(agents_dir: &Path, agent_id: &str) -> String {
    agents_dir.join(agent_id).display().to_string()
}

pub(crate) fn agent_to_list_item(
    agent: rushdino_agent::AgentTemplate,
    workspace: String,
) -> AgentListItem {
    let data_capable = rushdino_agent::teammate_is_data_capable(&agent);
    let display_name = agent
        .display_name
        .clone()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| humanize_agent_name(&agent.name));
    AgentListItem {
        id: agent.name.clone(),
        name: display_name,
        emoji: agent.icon.unwrap_or_else(|| "🤖".to_owned()),
        workspace,
        description: agent.description,
        system_prompt: agent.system_prompt,
        rules: agent.rules,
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
        color: agent.color,
        avatar: agent.avatar,
        space_owner: agent.space_owner,
        space_id: agent.space_id,
        space_lead: agent.space_lead,
        model_tier: agent.model_tier,
        profile_id: agent.profile_id,
        model: agent.model,
        effort: agent.effort.map(|level| level.as_str().to_owned()),
        resolved_model: None,
        model_source: None,
        mood: rushdino_agent::AgentMood::Idle,
        active_task: None,
        activity: None,
        pending_inbox_count: 0,
        pending_approval_count: 0,
        last_completed_at: None,
        last_outcome: None,
        last_outcome_at: None,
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

pub(crate) fn is_valid_agent_id(id: &str) -> bool {
    !id.is_empty() && !id.starts_with('.') && !id.contains('/') && !id.contains('\\')
}

pub(crate) async fn ensure_peer_bot_exists(state: &AppState, agent_id: &str) -> Result<()> {
    if !is_valid_agent_id(agent_id) || agent_id == rushdino_agent::agent_manager::MAIN_BOT_ID {
        return Err(AppError::Validation(
            "per-bot scoped memory only applies to peer bots".to_owned(),
        ));
    }
    let exists = match state.engine_opt() {
        Some(engine) => engine.agent_manager().get(agent_id).is_some(),
        None => offline_agent_manager(state).await?.get(agent_id).is_some(),
    };
    if !exists {
        return Err(AppError::NotFound(format!("unknown agent: {agent_id}")));
    }
    Ok(())
}

fn seat_notes(state: &AppState) -> rushdino_agent::agent_task_memory::AgentTaskMemory {
    rushdino_agent::agent_task_memory::AgentTaskMemory::new(state.pool())
}

async fn agent_memory(state: &AppState, agent_id: &str) -> Result<AgentMemoryResponse> {
    let versions = seat_notes(state).seat_notes(agent_id).await?;
    Ok(AgentMemoryResponse {
        agent_id: agent_id.to_owned(),
        content: versions.first().map(|v| v.text.clone()).unwrap_or_default(),
        versions,
    })
}

pub(crate) async fn read_agent_memory(
    state: &AppState,
    agent_id: &str,
) -> Result<AgentMemoryResponse> {
    ensure_peer_bot_exists(state, agent_id).await?;
    agent_memory(state, agent_id).await
}

/// Saves the operator's seat notes as a new version.
pub(crate) async fn write_agent_memory(
    state: &AppState,
    agent_id: &str,
    content: &str,
) -> Result<AgentMemoryResponse> {
    ensure_peer_bot_exists(state, agent_id).await?;
    seat_notes(state)
        .save_bot_memory(agent_id, content, "operator")
        .await?;
    agent_memory(state, agent_id).await
}

/// Saves the version before the newest again.
pub(crate) async fn undo_agent_memory(
    state: &AppState,
    agent_id: &str,
) -> Result<AgentMemoryResponse> {
    ensure_peer_bot_exists(state, agent_id).await?;
    seat_notes(state).undo_bot_memory(agent_id).await?;
    agent_memory(state, agent_id).await
}

pub(crate) fn format_bytes(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * KB;
    if bytes >= MB {
        format!("{:.1} MB", bytes as f64 / MB as f64)
    } else if bytes >= KB {
        format!("{:.1} KB", bytes as f64 / KB as f64)
    } else {
        format!("{bytes} B")
    }
}
