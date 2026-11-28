use axum::{
    extract::{Path, State},
    Json,
};
use serde::Serialize;

use rushdino_agent::sessions::{SessionDetail, SessionSummary};
use rushdino_common::Result;

use crate::state::AppState;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionsResponse {
    pub items: Vec<SessionSummary>,
}

pub async fn list_sessions(State(state): State<AppState>) -> Result<Json<SessionsResponse>> {
    let items = state.engine()?.list_sessions(None).await?;
    Ok(Json(SessionsResponse { items }))
}

pub async fn get_session(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<SessionDetail>> {
    Ok(Json(state.engine()?.session_detail(&id, None).await?))
}

pub async fn reset_session(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<SessionSummary>> {
    Ok(Json(
        state.engine()?.reset_session_summary(&id, None).await?,
    ))
}

pub async fn list_agent_sessions(State(state): State<AppState>) -> Result<Json<SessionsResponse>> {
    let items = state.engine()?.list_agent_sessions().await?;
    Ok(Json(SessionsResponse { items }))
}
