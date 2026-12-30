//! Skill catalog, listing, user-skill CRUD, and playbook validation.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use rushdino_agent::Skill;
use rushdino_common::{AppConfig, AppError, Result};

use super::{
    is_built_in_skill_name, offline_agent_manager, offline_skill_manager, parse_configured_ids,
};
use crate::state::AppState;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillRecord {
    pub name: String,
    pub description: String,
    pub instructions: String,
    pub path: String,
    pub tools: Vec<String>,
    /// Bundled / system skills — not editable or deletable via the dashboard API.
    pub is_built_in: bool,
    pub enabled: bool,
    /// Teammates that list the skill. Main can use any installed skill.
    pub used_by: Vec<SkillUser>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playbook: Option<rushdino_common::skill_format::PlaybookMeta>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillUser {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillsListResponse {
    pub items: Vec<SkillRecord>,
}

#[derive(Debug, Serialize)]
pub struct SelectableSkill {
    pub name: String,
    pub description: String,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playbook: Option<rushdino_common::skill_format::PlaybookMeta>,
}

#[derive(Debug, Serialize)]
pub struct SkillCatalogResponse {
    pub items: Vec<SelectableSkill>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct UpsertSkillRequest {
    pub name: String,
    pub description: String,
    pub instructions: String,
    pub tools: Option<Vec<String>>,
}

async fn skill_users_map(state: &AppState) -> Result<HashMap<String, Vec<SkillUser>>> {
    let templates = match state.engine_opt().as_ref() {
        Some(engine) => engine.list_agent_templates(),
        None => offline_agent_manager(&state.runtime).await?.list(),
    };
    let mut users = HashMap::<String, Vec<SkillUser>>::new();
    for agent in templates {
        let display = agent.label();
        for skill in parse_configured_ids(agent.skills.as_deref()) {
            users.entry(skill).or_default().push(SkillUser {
                id: agent.id.clone(),
                name: display.clone(),
            });
        }
    }
    Ok(users)
}

pub(crate) fn list_skill_catalog(state: &AppState) -> Result<SkillCatalogResponse> {
    let engine = state.engine_opt();
    let config = state.config();
    let skills = match engine.as_ref() {
        Some(engine) => engine.list_skills()?,
        None => offline_skill_manager(state).list()?,
    };
    let mut items: Vec<_> = skills
        .into_iter()
        .filter(|skill| !config.capabilities.disabled_skills.contains(&skill.name))
        .map(|skill| SelectableSkill {
            name: skill.name,
            description: skill.description,
            enabled: true,
            playbook: skill.playbook,
        })
        .collect();
    items.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(SkillCatalogResponse { items })
}

pub(crate) async fn list_skills_detailed(state: &AppState) -> Result<SkillsListResponse> {
    let engine = state.engine_opt();
    let config = state.config();
    let mut users = skill_users_map(state).await?;
    let offline_mgr = engine.is_none().then(|| offline_skill_manager(state));
    let skill_mgr = engine
        .as_ref()
        .map(|e| e.skill_manager())
        .or(offline_mgr.as_ref())
        .expect("skill manager available");
    let mut items = skill_mgr
        .list()?
        .into_iter()
        .map(|skill| {
            let used_by = users.remove(&skill.name).unwrap_or_default();
            map_skill(config.as_ref(), skill, used_by)
        })
        .collect::<Vec<_>>();
    items.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(SkillsListResponse { items })
}

pub(crate) async fn upsert_user_skill(
    state: &AppState,
    payload: UpsertSkillRequest,
) -> Result<SkillRecord> {
    if is_built_in_skill_name(&payload.name) {
        return Err(AppError::Validation(format!(
            "cannot modify built-in skill {:?}",
            payload.name
        )));
    }
    if let Some(plugin_id) = owning_plugin(state, &payload.name) {
        return Err(AppError::Validation(format!(
            "skill {:?} is managed by plugin {:?}; manage it from Plugins",
            payload.name, plugin_id
        )));
    }
    let config = state.config();
    let skill = Skill {
        name: payload.name,
        description: payload.description,
        instructions: payload.instructions,
        tools: payload.tools,
        metadata: Default::default(),
        license: None,
        compatibility: None,
        playbook: None,
        plugin_id: None,
    };
    match state.engine_opt() {
        Some(engine) => {
            engine.save_skill(&skill)?;
        }
        None => {
            offline_skill_manager(state).save(&skill)?;
        }
    }
    let used_by = skill_users_map(state)
        .await?
        .remove(&skill.name)
        .unwrap_or_default();
    Ok(map_skill(config.as_ref(), skill, used_by))
}

pub(crate) fn delete_user_skill(state: &AppState, name: &str) -> Result<()> {
    if name.is_empty() {
        return Err(AppError::Validation("invalid skill name".to_owned()));
    }
    if is_built_in_skill_name(name) {
        return Err(AppError::Validation(format!(
            "cannot delete built-in skill {:?}",
            name
        )));
    }
    if let Some(plugin_id) = owning_plugin(state, name) {
        return Err(AppError::Validation(format!(
            "skill {:?} is managed by plugin {:?}; manage it from Plugins",
            name, plugin_id
        )));
    }
    match state.engine_opt() {
        Some(engine) => engine.delete_skill(name)?,
        None => offline_skill_manager(state).delete(name)?,
    }
    Ok(())
}

fn owning_plugin(state: &AppState, name: &str) -> Option<String> {
    let engine = state.engine_opt();
    let offline = engine.is_none().then(|| offline_skill_manager(state));
    let skill_mgr = engine
        .as_ref()
        .map(|e| e.skill_manager())
        .or(offline.as_ref())
        .expect("skill manager available");
    skill_mgr
        .list()
        .ok()?
        .into_iter()
        .find(|skill| skill.name == name)
        .and_then(|skill| skill.plugin_id)
}

fn map_skill(config: &AppConfig, skill: Skill, used_by: Vec<SkillUser>) -> SkillRecord {
    let is_built_in = is_built_in_skill_name(&skill.name);
    let path = match skill.plugin_id.as_deref() {
        Some(plugin_id) => config
            .data_dir
            .join(
                if rushdino_common::plugins::find_plugin(plugin_id).is_some() {
                    "builtin-plugins"
                } else {
                    "plugins"
                },
            )
            .join(plugin_id)
            .join("skills")
            .join(&skill.name)
            .join("SKILL.md"),
        None => config
            .data_dir
            .join("skills")
            .join(&skill.name)
            .join("SKILL.md"),
    }
    .display()
    .to_string();
    SkillRecord {
        enabled: !config.capabilities.disabled_skills.contains(&skill.name),
        path,
        name: skill.name,
        description: skill.description,
        instructions: skill.instructions,
        tools: skill.tools.unwrap_or_default(),
        is_built_in,
        used_by,
        plugin_id: skill.plugin_id,
        playbook: skill.playbook,
    }
}

pub(super) fn validate_playbook_skill(state: &AppState, skill_name: Option<&str>) -> Result<()> {
    let Some(name) = skill_name.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(());
    };
    rushdino_common::skill_format::validate_name(name)?;
    let engine = state.engine_opt();
    let offline = engine.is_none().then(|| offline_skill_manager(state));
    let skill_mgr = engine
        .as_ref()
        .map(|e| e.skill_manager())
        .or(offline.as_ref())
        .expect("skill manager available");
    skill_mgr.snapshot(name).map_err(|err| {
        AppError::Validation(format!(
            "playbook skill `{name}` is unavailable or disabled: {err}"
        ))
    })?;
    Ok(())
}
