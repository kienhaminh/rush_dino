use axum::{
    extract::{Path as AxumPath, State},
    Json,
};
use serde::Deserialize;

use rushdino_common::Result;

use crate::{
    soul_memory_service::{
        self, RegisteredToolsResponse, SoulMemoryFile, SoulMemoryStateResponse,
        SystemPromptResponse,
    },
    state::AppState,
};

pub async fn get_soul_memory_state(
    State(state): State<AppState>,
) -> Result<Json<SoulMemoryStateResponse>> {
    Ok(Json(soul_memory_service::get_soul_memory_state(&state).await?))
}

pub async fn get_system_prompt(
    State(state): State<AppState>,
) -> Result<Json<SystemPromptResponse>> {
    Ok(Json(soul_memory_service::get_system_prompt(&state).await?))
}

pub async fn get_registered_tools(
    State(state): State<AppState>,
) -> Result<Json<RegisteredToolsResponse>> {
    Ok(Json(soul_memory_service::get_registered_tools(&state).await?))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PatchCoreFileRequest {
    pub filename: String,
    pub content: String,
}

pub async fn patch_core_file(
    State(state): State<AppState>,
    Json(req): Json<PatchCoreFileRequest>,
) -> Result<Json<SoulMemoryFile>> {
    Ok(Json(soul_memory_service::write_core_file(
        &state,
        &req.filename,
        &req.content,
    )?))
}

#[derive(Debug, Deserialize)]
pub struct PutDailyMemoryRequest {
    pub content: String,
}

pub async fn put_daily_memory_file(
    State(state): State<AppState>,
    AxumPath(date): AxumPath<String>,
    Json(req): Json<PutDailyMemoryRequest>,
) -> Result<Json<SoulMemoryFile>> {
    Ok(Json(soul_memory_service::write_daily_memory_file(
        &state,
        &date,
        &req.content,
    )?))
}
