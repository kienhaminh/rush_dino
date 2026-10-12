use axum::{
    extract::{Path, State},
    Json,
};
use serde::{Deserialize, Serialize};

use rushdino_agent::{experiments::SkillEvals, Skill};
use rushdino_common::{AppError, Result};

use crate::{
    routes::agent_view::{humanize_agent_name, parse_configured_ids},
    state::AppState,
};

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
    /// The skill's eval suite; none for a skill the operator wrote.
    pub evals: Option<SkillEvals>,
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

/// Picker metadata excludes bodies and evaluation suites until a skill is selected.
pub async fn skill_catalog(State(state): State<AppState>) -> Result<Json<SkillCatalogResponse>> {
    let engine = state.engine()?;
    let config = state.config();
    let mut items: Vec<_> = engine
        .list_skills()?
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
    let engine = state.engine()?;
    let config = state.config();
    let mut users = std::collections::HashMap::<String, Vec<SkillUser>>::new();
    for agent in engine.list_agent_templates() {
        for skill in parse_configured_ids(agent.skills.as_deref()) {
            users.entry(skill).or_default().push(SkillUser {
                id: agent.name.clone(),
                name: humanize_agent_name(&agent.name),
            });
        }
    }
    let mut evals = engine.suites().skill_evals().await?;
    let mut items = engine
        .list_skills()?
        .into_iter()
        .map(|skill| {
            let used_by = users.remove(&skill.name).unwrap_or_default();
            let evals = evals.remove(&skill.name);
            map_skill(config.as_ref(), skill, used_by, evals)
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
    let engine = state.engine()?;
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
    engine.save_skill(&skill)?;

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
    let engine = state.engine()?;
    engine.delete_skill(&name)?;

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
    evals: Option<SkillEvals>,
) -> SkillRecord {
    let is_built_in = is_built_in_skill_name(&skill.name);
    SkillRecord {
        enabled: !config.capabilities.disabled_skills.contains(&skill.name),
        path: config
            .data_dir
            .join("skills")
            .join(&skill.name)
            .join("SKILL.md")
            .display()
            .to_string(),
        name: skill.name,
        description: skill.description,
        instructions: skill.instructions,
        tools: skill.tools.unwrap_or_default(),
        is_built_in,
        used_by,
        evals,
    }
}
