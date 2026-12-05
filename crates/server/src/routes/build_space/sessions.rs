use axum::{
    extract::{Path as AxumPath, Query, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use rushdino_common::Result;

use crate::routes::common::DeleteAck;
use crate::spaces::build::{
    BuildSession, CreateSessionRequest, SendSessionMessageRequest, UpdateSessionRequest,
};
use crate::state::AppState;

use super::PinRequest;

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListSessionsQuery {
    pub status: Option<String>,
    pub repo_id: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteSessionQuery {
    #[serde(default)]
    pub force: bool,
}

/// Pins or unpins a session for the sidebar; `updated_at`, and so list order, stays as it is.
pub async fn pin_session(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<PinRequest>,
) -> Result<Json<BuildSession>> {
    Ok(Json(
        state
            .build_store()
            .pin_session(state.runtime.agent_runtime().as_ref(), &id, payload.pinned)
            .await?,
    ))
}

pub async fn list_sessions(
    State(state): State<AppState>,
    Query(query): Query<ListSessionsQuery>,
) -> Result<Json<Value>> {
    let items = state
        .build_store()
        .list_sessions(
            state.runtime.agent_runtime().as_ref(),
            query.status.as_deref(),
            query.repo_id.as_deref(),
        )
        .await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn create_session(
    State(state): State<AppState>,
    Json(payload): Json<CreateSessionRequest>,
) -> Result<Json<BuildSession>> {
    Ok(Json(
        state
            .build_store()
            .create_session(&state.runtime, &state.operator.principal().id, payload)
            .await?,
    ))
}

pub async fn get_session(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    Ok(Json(
        state
            .build_store()
            .get_session(state.runtime.agent_runtime().as_ref(), &id)
            .await?,
    ))
}

pub async fn update_session(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<UpdateSessionRequest>,
) -> Result<Json<BuildSession>> {
    Ok(Json(
        state
            .build_store()
            .update_session(state.runtime.agent_runtime().as_ref(), &id, payload)
            .await?,
    ))
}

pub async fn send_session_message(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<SendSessionMessageRequest>,
) -> Result<Json<Value>> {
    Ok(Json(
        state
            .build_store()
            .send_session_message(&state.runtime, &state.operator.principal().id, &id, payload)
            .await?,
    ))
}

pub async fn delete_session(
    AxumPath(id): AxumPath<String>,
    Query(query): Query<DeleteSessionQuery>,
    State(state): State<AppState>,
) -> Result<Json<DeleteAck>> {
    state
        .build_store()
        .delete_session(state.runtime.background_processes(), &id, query.force)
        .await?;
    Ok(Json(DeleteAck::new(id)))
}

/// Bytes a session's worktree takes on disk, measured now.
pub async fn session_disk(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    Ok(Json(
        state
            .build_store()
            .session_disk(state.runtime.agent_runtime().as_ref(), &id)
            .await?,
    ))
}
