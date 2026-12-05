//! Space management routes: list, toggle, query, and uninstall Spaces (operator-only).

use axum::{
    extract::{Path, State},
    Json,
};
use rushdino_common::{AppError, Result};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    spaces::{install_space_and_enable, toggle_space_enabled, uninstall_space, SpaceView},
    state::AppState,
};

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
pub struct ToggleSpaceRequest {
    pub enabled: Option<bool>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct InstallSpaceRequest {
    pub source: String,
}

#[derive(Debug, Deserialize)]
pub struct QuerySpaceRequest {
    pub tool: String,
    #[serde(default = "default_args")]
    pub args: Value,
}

fn default_args() -> Value {
    json!({})
}

pub async fn list_spaces(State(state): State<AppState>) -> Result<Json<Vec<SpaceView>>> {
    match state.runtime.spaces() {
        Some(spaces) => Ok(Json(spaces.status().await?)),
        None => Ok(Json(Vec::new())),
    }
}

pub async fn list_space_catalog() -> Json<&'static [rushdino_space::BundledSpaceSpec]> {
    Json(rushdino_space::bundled_space_catalog())
}

pub async fn install_space(
    State(state): State<AppState>,
    Json(payload): Json<InstallSpaceRequest>,
) -> Result<Json<SpaceView>> {
    Ok(Json(
        install_space_and_enable(&state.runtime, &payload.source).await?,
    ))
}

pub async fn toggle_space(
    Path(id): Path<String>,
    State(state): State<AppState>,
    payload: Option<Json<ToggleSpaceRequest>>,
) -> Result<Json<SpaceView>> {
    let want_enabled = payload.and_then(|Json(body)| body.enabled);
    Ok(Json(
        toggle_space_enabled(&state.runtime, &id, want_enabled).await?,
    ))
}

pub async fn query_space(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<QuerySpaceRequest>,
) -> Result<Json<Value>> {
    let spaces = state
        .runtime
        .spaces()
        .ok_or_else(|| AppError::NotFound(format!("space `{id}` is not in this build")))?;
    let result = spaces.query(&id, &payload.tool, payload.args).await?;
    Ok(Json(result))
}

pub async fn uninstall_space_route(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    let backup = uninstall_space(&state.runtime, &id).await?;
    Ok(Json(json!({ "id": id, "backup": backup })))
}
