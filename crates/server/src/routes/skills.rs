use axum::{
    extract::{Path, State},
    Json,
};
use serde::{Deserialize, Serialize};

use rushdino_agent::{Skill, SkillManager};
use rushdino_common::{AppError, Result};

use crate::{
    routes::{
        agent_view::{humanize_agent_name, parse_configured_ids},
        agents::offline_agent_manager,
    },
    state::AppState,
};

fn offline_skill_manager(state: &AppState) -> SkillManager {
    let config = state.config();
    let manager = SkillManager::new(config.data_dir.join("skills"))
        .with_disabled(config.capabilities.disabled_skills.clone());
    if let Some(spaces) = state.runtime.spaces() {
        manager.set_space_skills(spaces.active_skills());
    }
    manager
}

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
}

#[derive(Debug, Serialize)]
pub struct SkillCatalogResponse {
    pub items: Vec<SelectableSkill>,
}

/// Picker metadata excludes bodies until a skill is selected.
pub async fn skill_catalog(State(state): State<AppState>) -> Result<Json<SkillCatalogResponse>> {
    let engine = state.engine_opt();
    let config = state.config();
    let skills = match engine.as_ref() {
        Some(engine) => engine.list_skills()?,
        None => offline_skill_manager(&state).list()?,
    };
    let mut items: Vec<_> = skills
        .into_iter()
        .filter(|skill| !config.capabilities.disabled_skills.contains(&skill.name))
        .map(|skill| SelectableSkill {
            name: skill.name,
            description: skill.description,
            enabled: true,
        })
        .collect();
    items.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(Json(SkillCatalogResponse { items }))
}

#[derive(Debug, Deserialize)]
pub struct UpsertSkillRequest {
    pub name: String,
    pub description: String,
    pub instructions: String,
    pub tools: Option<Vec<String>>,
}

pub async fn list_skills(State(state): State<AppState>) -> Result<Json<SkillsListResponse>> {
    let engine = state.engine_opt();
    let config = state.config();
    let templates = match engine.as_ref() {
        Some(engine) => engine.list_agent_templates(),
        None => offline_agent_manager(&state).await?.list(),
    };
    let mut users = std::collections::HashMap::<String, Vec<SkillUser>>::new();
    for agent in templates {
        let display = agent
            .display_name
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| humanize_agent_name(&agent.name));
        for skill in parse_configured_ids(agent.skills.as_deref()) {
            users.entry(skill).or_default().push(SkillUser {
                id: agent.name.clone(),
                name: display.clone(),
            });
        }
    }
    let offline_mgr = engine.is_none().then(|| offline_skill_manager(&state));
    let skill_mgr = engine
        .as_ref()
        .map(|e| e.skill_manager())
        .or(offline_mgr.as_ref())
        .expect("skill manager available");
    let mut items = skill_mgr
        .list()?
        .into_iter()
        .map(|skill| {
            let space_owner = skill_mgr.space_owner(&skill.name);
            let used_by = users.remove(&skill.name).unwrap_or_default();
            map_skill(config.as_ref(), skill, used_by, space_owner.as_deref())
        })
        .collect::<Vec<_>>();
    items.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(Json(SkillsListResponse { items }))
}

pub async fn upsert_skill(
    State(state): State<AppState>,
    Json(payload): Json<UpsertSkillRequest>,
) -> Result<Json<SkillRecord>> {
    if is_built_in_skill_name(&payload.name) {
        return Err(AppError::Validation(format!(
            "cannot modify built-in skill {:?}",
            payload.name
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
    };
    match state.engine_opt() {
        Some(engine) => {
            engine.save_skill(&skill)?;
        }
        None => {
            offline_skill_manager(&state).save(&skill)?;
        }
    }

    Ok(Json(map_skill(config.as_ref(), skill, Vec::new(), None)))
}

pub async fn delete_skill(
    Path(name): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>> {
    if name.is_empty() {
        return Err(AppError::Validation("invalid skill name".to_owned()));
    }
    if is_built_in_skill_name(&name) {
        return Err(AppError::Validation(format!(
            "cannot delete built-in skill {:?}",
            name
        )));
    }
    match state.engine_opt() {
        Some(engine) => engine.delete_skill(&name)?,
        None => offline_skill_manager(&state).delete(&name)?,
    }

    Ok(Json(serde_json::json!({ "deleted": true, "name": name })))
}

/// Skills RushDino ships; not editable or deletable via the API.
pub fn is_built_in_skill_name(name: &str) -> bool {
    rushdino_common::skills::is_bundled(name)
}

fn map_skill(
    config: &rushdino_common::AppConfig,
    skill: Skill,
    used_by: Vec<SkillUser>,
    space_owner: Option<&str>,
) -> SkillRecord {
    let is_built_in = is_built_in_skill_name(&skill.name) || space_owner.is_some();
    let path = match space_owner {
        Some(owner) => format!("space:{owner}/skills/{}/SKILL.md", skill.name),
        None => config
            .data_dir
            .join("skills")
            .join(&skill.name)
            .join("SKILL.md")
            .display()
            .to_string(),
    };
    SkillRecord {
        enabled: !config.capabilities.disabled_skills.contains(&skill.name),
        path,
        name: skill.name,
        description: skill.description,
        instructions: skill.instructions,
        tools: skill.tools.unwrap_or_default(),
        is_built_in,
        used_by,
    }
}
