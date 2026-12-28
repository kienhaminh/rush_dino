use axum::{
    extract::{Path, State},
    Json,
};

pub use crate::workspace_services::{
    InstallPluginRequest, PluginRecord, PluginsListResponse, UpdatePluginRequest,
};
use crate::{routes::common::DeleteAck, state::AppState, workspace_services};
use rushdino_common::Result;

pub async fn list_plugins(State(state): State<AppState>) -> Result<Json<PluginsListResponse>> {
    Ok(Json(workspace_services::list_plugins(&state).await?))
}

pub async fn install_plugin(
    State(state): State<AppState>,
    Json(payload): Json<InstallPluginRequest>,
) -> Result<Json<PluginRecord>> {
    Ok(Json(
        workspace_services::install_plugin(&state, payload).await?,
    ))
}

pub async fn update_plugin(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<UpdatePluginRequest>,
) -> Result<Json<PluginRecord>> {
    Ok(Json(
        workspace_services::update_plugin(&state, &id, payload).await?,
    ))
}

pub async fn uninstall_plugin(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<DeleteAck>> {
    workspace_services::uninstall_plugin(&state, &id).await?;
    Ok(Json(DeleteAck::new(id)))
}
