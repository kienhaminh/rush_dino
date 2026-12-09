use axum::{extract::State, Json};
use rushdino_common::updates::{UpdateMode, UpdateStatusSnapshot};
use rushdino_common::Result;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

use crate::state::AppState;

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ApiUpdateMode {
    Off,
    Download,
    Auto,
}

impl From<ApiUpdateMode> for UpdateMode {
    fn from(value: ApiUpdateMode) -> Self {
        match value {
            ApiUpdateMode::Off => Self::Off,
            ApiUpdateMode::Download => Self::Download,
            ApiUpdateMode::Auto => Self::Auto,
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdateModeRequest {
    pub mode: ApiUpdateMode,
}

pub async fn status_handler() -> Result<Json<UpdateStatusSnapshot>> {
    Ok(Json(crate::update_maintenance::update_status()?))
}

pub async fn set_mode_handler(
    Json(req): Json<UpdateModeRequest>,
) -> Result<Json<UpdateStatusSnapshot>> {
    Ok(Json(crate::update_maintenance::set_update_mode(
        req.mode.into(),
    )?))
}

pub async fn check_handler(State(state): State<AppState>) -> Result<Json<UpdateStatusSnapshot>> {
    Ok(Json(
        crate::update_maintenance::check_for_updates(&state).await?,
    ))
}

pub async fn retry_handler() -> Result<Json<UpdateStatusSnapshot>> {
    Ok(Json(crate::update_maintenance::retry_update().await?))
}

pub async fn trigger_upgrade() -> Result<Json<serde_json::Value>> {
    crate::update_maintenance::request_managed_action("apply-request").await?;
    Ok(Json(json!({ "status": "queued" })))
}

pub async fn readiness_handler(State(state): State<AppState>) -> Result<Json<serde_json::Value>> {
    let readiness = crate::update_maintenance::check_readiness(&state).await?;
    Ok(Json(json!(readiness)))
}

pub async fn prepare_handler(State(state): State<AppState>) -> Result<Json<serde_json::Value>> {
    let readiness = crate::update_maintenance::prepare_update(&state).await?;
    Ok(Json(json!(readiness)))
}

pub async fn cancel_handler(State(state): State<AppState>) -> Result<Json<serde_json::Value>> {
    crate::update_maintenance::cancel_update(&state).await?;
    Ok(Json(json!({ "status": "cancelled" })))
}
