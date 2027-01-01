//! Built-in and local plugin install, enable/disable, and uninstall endpoints (`/api/plugins`).
use axum::{
    Json,
    extract::{Path, State},
};
use rushdino_common::Result;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub(crate) struct InstallPluginRequest {
    pub id: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct UpdatePluginRequest {
    pub enabled: bool,
}

pub(crate) async fn list(State(state): State<AppState>) -> Result<Json<Value>> {
    let items = state.plugins.list_plugins().await?;
    Ok(Json(json!({ "items": items })))
}

pub(crate) async fn install(
    State(state): State<AppState>,
    Json(payload): Json<InstallPluginRequest>,
) -> Result<Json<Value>> {
    let record = state.plugins.install(&payload.id).await?;
    Ok(Json(serde_json::to_value(record).unwrap_or(Value::Null)))
}

pub(crate) async fn update(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<UpdatePluginRequest>,
) -> Result<Json<Value>> {
    let record = state.plugins.set_enabled(&id, payload.enabled).await?;
    Ok(Json(serde_json::to_value(record).unwrap_or(Value::Null)))
}

pub(crate) async fn delete(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    state.plugins.uninstall(&id).await?;
    Ok(Json(json!({ "id": id, "deleted": true })))
}
