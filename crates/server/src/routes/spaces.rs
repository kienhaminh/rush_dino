//! Space management routes: list, toggle, query, and uninstall Spaces (operator-only).

use axum::{
    extract::{Path, State},
    Json,
};
use rushdino_common::{AppConfig, AppError, Result};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{spaces::SpaceView, state::AppState};

#[derive(Debug, Default, Deserialize)]
pub struct ToggleSpaceRequest {
    pub enabled: Option<bool>,
}

#[derive(Debug, Deserialize)]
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
    let spaces = state
        .runtime
        .spaces()
        .ok_or_else(|| AppError::Validation("spaces runtime is not initialized".into()))?;
    let id = spaces.install_package(&payload.source).await?;

    let _config_guard = state.runtime.config_write_lock.lock().await;
    let _config_file_guard = state.runtime.lock_config_file().await?;
    let mut updated = AppConfig::load_from_path(&state.config_path)?;
    if !updated.spaces.enabled.iter().any(|item| item == &id) {
        updated.spaces.enabled.push(id.clone());
    }
    updated.save_to_path(&state.config_path)?;
    state.runtime.switch_spaces(&updated.spaces).await;

    let view = spaces
        .status()
        .await?
        .into_iter()
        .find(|space| space.id == id)
        .ok_or_else(|| AppError::NotFound(format!("space `{id}` is not installed")))?;
    Ok(Json(view))
}

pub async fn toggle_space(
    Path(id): Path<String>,
    State(state): State<AppState>,
    payload: Option<Json<ToggleSpaceRequest>>,
) -> Result<Json<SpaceView>> {
    let spaces = state
        .runtime
        .spaces()
        .ok_or_else(|| AppError::NotFound(format!("space `{id}` is not in this build")))?;
    spaces.ledger().space(&id)?;

    let want_enabled = payload.and_then(|Json(body)| body.enabled);
    let _config_guard = state.runtime.config_write_lock.lock().await;
    let _config_file_guard = state.runtime.lock_config_file().await?;
    let mut updated = AppConfig::load_from_path(&state.config_path)?;
    let currently_enabled = updated.spaces.enabled.iter().any(|item| item == &id);
    let next_enabled = want_enabled.unwrap_or(!currently_enabled);
    if next_enabled {
        if !currently_enabled {
            updated.spaces.enabled.push(id.clone());
        }
    } else {
        updated.spaces.enabled.retain(|item| item != &id);
    }
    updated.save_to_path(&state.config_path)?;
    state.runtime.switch_spaces(&updated.spaces).await;

    let view = spaces
        .status()
        .await?
        .into_iter()
        .find(|space| space.id == id)
        .ok_or_else(|| AppError::NotFound(format!("space `{id}` is not in this build")))?;
    Ok(Json(view))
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

pub async fn uninstall_space(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    let spaces = state
        .runtime
        .spaces()
        .ok_or_else(|| AppError::NotFound(format!("space `{id}` is not in this build")))?;
    let backup = spaces.uninstall(&id).await?;
    Ok(Json(json!({ "id": id, "backup": backup })))
}
