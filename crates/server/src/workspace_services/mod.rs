//! Shared bot workspace, offline manager, skill, and routine service helpers.

mod bots;
mod plugins;
mod routines;
mod skills;

use std::{collections::HashSet, path::Path};

use serde::Serialize;

use rushdino_agent::{AgentManager, SkillManager};
use rushdino_common::Result;

use crate::{runtime_state::RuntimeState, state::AppState};

pub(crate) use bots::{
    bot_filter, delete_agent, get_agent, get_agent_runtime, get_main_agent, list_agents,
    optional_bot_filter, persist_agent, resume_agent, send_direct_message, update_agent,
};
pub use bots::{AgentListItem, AgentRuntimeResponse};
pub(crate) use plugins::{
    enabled_plugin_ids, install_plugin, list_plugins, uninstall_plugin, update_plugin,
};
pub use plugins::{InstallPluginRequest, PluginRecord, PluginsListResponse, UpdatePluginRequest};
pub(crate) use routines::{
    create_loop, delete_loop, get_loop, list_loop_runs, list_loops, update_loop,
};
pub(crate) use skills::{
    delete_user_skill, list_skill_catalog, list_skills_detailed, upsert_user_skill,
};
pub use skills::{SkillCatalogResponse, SkillRecord, SkillsListResponse, UpsertSkillRequest};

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

pub(crate) async fn offline_agent_manager(runtime: &RuntimeState) -> Result<AgentManager> {
    let manager = AgentManager::with_pool(runtime.pool(), runtime.config().data_dir.join("agents"));
    manager.hydrate().await?;
    Ok(manager)
}

pub(crate) fn offline_skill_manager(state: &AppState) -> SkillManager {
    let config = state.config();
    state
        .runtime
        .skills
        .clone()
        .with_disabled(config.capabilities.disabled_skills.clone())
}

/// Skills RushDino ships; not editable or deletable via the API.
pub(crate) fn is_built_in_skill_name(name: &str) -> bool {
    rushdino_common::skills::is_bundled(name)
}

pub(crate) fn agent_workspace(agents_dir: &Path, agent_id: &str) -> String {
    agents_dir.join(agent_id).display().to_string()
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
