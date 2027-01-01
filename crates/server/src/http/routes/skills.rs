//! Skill listing, detail inspection, and user skill create/delete endpoints (`/api/skills`).
use axum::{
    Json,
    extract::{Path, State},
};
use rushdino_agent::plugin::NewSkill;
use rushdino_common::Result;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub(crate) struct SaveSkillRequest {
    pub name: String,
    pub description: String,
    pub instructions: String,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
}

pub(crate) async fn list(State(state): State<AppState>) -> Result<Json<Value>> {
    let items: Vec<Value> = state
        .plugins
        .list_skills()
        .await?
        .into_iter()
        .map(skill_json)
        .collect();
    Ok(Json(json!({ "items": items })))
}

pub(crate) async fn get(
    Path(name): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    let skill = state.plugins.get_skill(&name).await?;
    Ok(Json(skill_json(skill)))
}

pub(crate) async fn save(
    State(state): State<AppState>,
    Json(payload): Json<SaveSkillRequest>,
) -> Result<Json<Value>> {
    let saved = state
        .plugins
        .save_user_skill(NewSkill {
            name: payload.name,
            description: payload.description,
            instructions: payload.instructions,
            category: payload.category,
            tags: payload.tags,
        })
        .await?;
    Ok(Json(skill_json(saved)))
}

pub(crate) async fn delete(
    Path(name): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    state.plugins.delete_user_skill(&name).await?;
    Ok(Json(json!({ "name": name, "deleted": true })))
}

fn skill_json(skill: rushdino_agent::plugin::SkillRecord) -> Value {
    let mut val = serde_json::to_value(skill).unwrap_or_else(|_| json!({}));
    if let Some(obj) = val.as_object_mut() {
        obj.insert("usedBy".into(), json!([]));
    }
    val
}
