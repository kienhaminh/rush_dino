use axum::{
    extract::{Path, Query, State},
    http::HeaderMap,
    Json,
};
use serde::Serialize;

use rushdino_agent::sessions::{SessionDetail, SessionFilter, SessionSummary};
use rushdino_common::Result;

use crate::state::AppState;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionsResponse {
    pub items: Vec<SessionSummary>,
}

pub async fn list_sessions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(filter): Query<SessionFilter>,
) -> Result<Json<SessionsResponse>> {
    let caller = super::caller(&headers);
    let items = state
        .engine()?
        .list_sessions(&filter, caller.as_ref())
        .await?;
    Ok(Json(SessionsResponse { items }))
}

pub async fn get_session(
    Path(id): Path<String>,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<super::conversations::EpochQuery>,
) -> Result<Json<SessionDetail>> {
    let caller = super::caller(&headers);
    Ok(Json(
        state
            .engine()?
            .session_detail(&id, caller.as_ref(), query.pending)
            .await?,
    ))
}

pub async fn reset_session(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<SessionSummary>> {
    Ok(Json(state.engine()?.reset_session_summary(&id).await?))
}

pub async fn list_agent_sessions(State(state): State<AppState>) -> Result<Json<SessionsResponse>> {
    let items = state.engine()?.list_agent_sessions().await?;
    Ok(Json(SessionsResponse { items }))
}
