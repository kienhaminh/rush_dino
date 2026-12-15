use axum::{
    extract::{Path, State},
    Json,
};

use rushdino_common::Result;

pub use crate::agent_workspace_service::{
    SkillCatalogResponse, SkillRecord, SkillsListResponse, UpsertSkillRequest,
};
use crate::{agent_workspace_service, state::AppState};

/// Picker metadata excludes bodies until a skill is selected.
pub async fn skill_catalog(State(state): State<AppState>) -> Result<Json<SkillCatalogResponse>> {
    Ok(Json(agent_workspace_service::list_skill_catalog(&state)?))
}

pub async fn list_skills(State(state): State<AppState>) -> Result<Json<SkillsListResponse>> {
    Ok(Json(
        agent_workspace_service::list_skills_detailed(&state).await?,
    ))
}

pub async fn upsert_skill(
    State(state): State<AppState>,
    Json(payload): Json<UpsertSkillRequest>,
) -> Result<Json<SkillRecord>> {
    Ok(Json(
        agent_workspace_service::upsert_user_skill(&state, payload).await?,
    ))
}

pub async fn delete_skill(
    Path(name): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>> {
    agent_workspace_service::delete_user_skill(&state, &name)?;
    Ok(Json(serde_json::json!({ "deleted": true, "name": name })))
}

pub async fn sync_skills(
    State(state): State<AppState>,
) -> Result<Json<rushdino_common::asset_sync::SkillSyncReport>> {
    let report = rushdino_common::asset_sync::sync_skills_online(&state.config().data_dir).await?;
    Ok(Json(report))
}
