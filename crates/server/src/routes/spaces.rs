//! My Space catalog, file chats and Results. File contents stay on the desktop.

use axum::{
    extract::{Path as AxumPath, Query, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use rushdino_common::Result;

use crate::spaces::{FileDetail, FileMessageRequest, Presence, Space, SpaceResult, SpaceStore};
use crate::state::AppState;

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PathRequest {
    pub path: String,
}

#[derive(Debug, Deserialize)]
pub struct PathQuery {
    pub path: String,
}

fn store(state: &AppState) -> SpaceStore {
    state.space_store()
}

pub async fn list_spaces(State(state): State<AppState>) -> Result<Json<Value>> {
    Ok(Json(json!({ "items": store(&state).list().await? })))
}

pub async fn personal_space(State(state): State<AppState>) -> Result<Json<Space>> {
    Ok(Json(store(&state).personal().await?))
}

pub async fn get_space(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Space>> {
    Ok(Json(store(&state).get(&id).await?))
}

pub async fn tree(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    Ok(Json(store(&state).tree(&id).await?))
}

pub async fn open_file(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<PathRequest>,
) -> Result<Json<FileDetail>> {
    Ok(Json(
        store(&state)
            .open(state.runtime.agent_runtime().as_ref(), &id, &payload.path)
            .await?,
    ))
}

pub async fn file_detail(
    AxumPath(id): AxumPath<String>,
    Query(query): Query<PathQuery>,
    State(state): State<AppState>,
) -> Result<Json<FileDetail>> {
    Ok(Json(
        store(&state)
            .detail(state.runtime.agent_runtime().as_ref(), &id, &query.path)
            .await?,
    ))
}

pub async fn send_message(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<FileMessageRequest>,
) -> Result<Json<Value>> {
    Ok(Json(
        store(&state)
            .send_message(&state.runtime, &state.operator.principal().id, &id, payload)
            .await?,
    ))
}

pub async fn results(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Vec<SpaceResult>>> {
    Ok(Json(store(&state).results(&id).await?))
}

pub async fn presence(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Vec<Presence>>> {
    Ok(Json(
        store(&state)
            .presence(state.runtime.agent_runtime().as_ref(), &id)
            .await?,
    ))
}

/// Each bot's cursor in an opened file: where its latest tool calls there work, and what they do.
pub async fn cursors(
    AxumPath(id): AxumPath<String>,
    Query(query): Query<PathQuery>,
    State(state): State<AppState>,
) -> Result<Json<Vec<crate::spaces::cursors::FileCursor>>> {
    let engine = state.engine_opt();
    Ok(Json(
        store(&state)
            .cursors(
                state.runtime.agent_runtime().as_ref(),
                engine
                    .as_ref()
                    .map(|e| e.tool_registry().activity().as_ref()),
                &id,
                &query.path,
            )
            .await?,
    ))
}

/// Link or refresh a desktop-owned subtree. The request contains metadata only.
pub async fn local(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<crate::spaces::hybrid::LocalRequest>,
) -> Result<Json<Value>> {
    crate::spaces::hybrid::apply(&state.pool(), &id, payload).await?;
    Ok(Json(json!({"ok": true})))
}
