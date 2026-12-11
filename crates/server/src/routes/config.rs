use axum::{extract::State, Json};
use serde_json::{Map, Value};

use rushdino_common::Result;

use crate::{config_service, state::AppState};

pub type ConfigPatchBody = Map<String, Value>;

pub async fn get_config(
    State(state): State<AppState>,
) -> Result<impl axum::response::IntoResponse> {
    let home = state
        .config_path()
        .parent()
        .unwrap_or(std::path::Path::new("."));
    let identity = rushdino_common::server_lifetime::home_id(home)?;
    Ok((
        [("x-rushdino-home-id", identity)],
        Json(config_service::read_config(&state)?),
    ))
}

/// PATCH /api/config — deep-merge the JSON body into the current config and save.
pub async fn patch_config(
    State(state): State<AppState>,
    Json(patch): Json<Value>,
) -> Result<Json<Value>> {
    Ok(Json(config_service::patch_config(&state, patch).await?))
}

/// POST /api/config/reload — read config.toml and credentials.toml again after they were edited
/// outside the server (`rushdino configure`), so a new provider works without a restart.
pub async fn reload_config(State(state): State<AppState>) -> Result<Json<Value>> {
    Ok(Json(config_service::reload_from_disk(&state).await?))
}

/// GET /api/credentials — return CredentialsConfig with all secret fields masked as "***".
pub async fn get_credentials(State(state): State<AppState>) -> Result<Json<Value>> {
    Ok(Json(config_service::read_credentials(&state)?))
}

/// PATCH /api/credentials — merge patch, skipping any field whose value is "***".
pub async fn patch_credentials(
    State(state): State<AppState>,
    Json(patch): Json<Value>,
) -> Result<Json<Value>> {
    Ok(Json(
        config_service::patch_credentials(&state, patch).await?,
    ))
}
