//! Routes for the Design Space (`builtin:design`): design files and Main's chat on each file
//! fenced to its folder (docs/features/space-design.md).
//! Shared domain logic lives in `crate::spaces::design`.

use axum::{
    extract::{Path as AxumPath, Query, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use rushdino_common::Result;

use crate::routes::common::DeleteAck;
#[cfg(test)]
use crate::spaces::design::design_prompt;
pub use crate::spaces::design::{DesignFile, DesignMessageRequest as SendMessageRequest};
use crate::state::AppState;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisterFileRequest {
    pub path: String,
    pub name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateFileRequest {
    pub name: String,
}

#[derive(Debug, Deserialize)]
pub struct FrameQuery {
    pub path: String,
}

pub async fn list_files(State(state): State<AppState>) -> Result<Json<Value>> {
    let items = state.design_store().list_files().await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn register_file(
    State(state): State<AppState>,
    Json(payload): Json<RegisterFileRequest>,
) -> Result<Json<DesignFile>> {
    Ok(Json(
        state
            .design_store()
            .register_file(&payload.path, payload.name.as_deref())
            .await?,
    ))
}

pub async fn update_file(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<UpdateFileRequest>,
) -> Result<Json<DesignFile>> {
    Ok(Json(
        state.design_store().update_file(&id, &payload.name).await?,
    ))
}

pub async fn delete_file(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<DeleteAck>> {
    state
        .design_store()
        .delete_file(state.runtime.background_processes().as_ref(), &id)
        .await?;
    Ok(Json(DeleteAck::new(id)))
}

pub async fn get_file(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    Ok(Json(state.design_store().get_file(&id).await?))
}

pub async fn get_frame(
    AxumPath(id): AxumPath<String>,
    Query(query): Query<FrameQuery>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    Ok(Json(
        state.design_store().get_frame(&id, &query.path).await?,
    ))
}

pub async fn send_message(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<SendMessageRequest>,
) -> Result<Json<Value>> {
    Ok(Json(
        state
            .design_store()
            .send_message(
                &state.runtime,
                &state.operator.principal().id,
                &id,
                payload,
            )
            .await?,
    ))
}

#[cfg(test)]
#[path = "design_space_tests.rs"]
mod tests;
