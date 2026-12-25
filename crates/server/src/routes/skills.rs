use axum::{
    extract::{Path, State},
    Json,
};

use rushdino_common::Result;

pub use crate::workspace_services::{
    SkillCatalogResponse, SkillRecord, SkillsListResponse, UpsertSkillRequest,
};
use crate::{state::AppState, workspace_services};

/// Picker metadata excludes bodies until a skill is selected.
pub async fn skill_catalog(State(state): State<AppState>) -> Result<Json<SkillCatalogResponse>> {
    Ok(Json(workspace_services::list_skill_catalog(&state)?))
}

pub async fn list_skills(State(state): State<AppState>) -> Result<Json<SkillsListResponse>> {
    Ok(Json(
        workspace_services::list_skills_detailed(&state).await?,
    ))
}

pub async fn upsert_skill(
    State(state): State<AppState>,
    Json(payload): Json<UpsertSkillRequest>,
) -> Result<Json<SkillRecord>> {
    Ok(Json(
        workspace_services::upsert_user_skill(&state, payload).await?,
    ))
}

pub async fn delete_skill(
    Path(name): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>> {
    workspace_services::delete_user_skill(&state, &name)?;
    Ok(Json(serde_json::json!({ "deleted": true, "name": name })))
}
