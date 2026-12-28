//! Signed operator endpoints. A bot's identity only comes from its own tool context.
use crate::state::AppState;
use axum::{
    extract::{Path, Query, State},
    Json,
};
use rushdino_agent::{
    groups::{CreateGroup, Group, GroupMessage, Groups, PostMessage, UpdateGroup},
    team_ops::OPERATOR_ID,
    AgentMessageStore,
};
use rushdino_common::Result;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

pub(super) fn groups(state: &AppState) -> Groups {
    state.engine_opt().map_or_else(
        || Groups::new(Arc::new(AgentMessageStore::new(state.pool()))),
        |engine| engine.groups(),
    )
}

#[derive(Deserialize)]
pub struct Page {
    before: Option<i64>,
    limit: Option<i64>,
}

pub async fn list(State(state): State<AppState>) -> Result<Json<Value>> {
    Ok(Json(
        json!({"items":groups(&state).list(OPERATOR_ID).await?}),
    ))
}
pub async fn create(
    State(state): State<AppState>,
    Json(req): Json<CreateGroup>,
) -> Result<Json<Group>> {
    Ok(Json(groups(&state).create(OPERATOR_ID, req).await?))
}
pub async fn get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(page): Query<Page>,
) -> Result<Json<Value>> {
    Ok(Json(json!(
        groups(&state)
            .get(OPERATOR_ID, &id, page.before, page.limit.unwrap_or(80))
            .await?
    )))
}
pub async fn update(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<UpdateGroup>,
) -> Result<Json<Group>> {
    Ok(Json(groups(&state).update(OPERATOR_ID, &id, req).await?))
}
pub async fn post(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<PostMessage>,
) -> Result<Json<GroupMessage>> {
    Ok(Json(groups(&state).post(OPERATOR_ID, &id, req).await?))
}

/// Stops every bot working in the group.
pub async fn stop(State(state): State<AppState>, Path(id): Path<String>) -> Result<Json<Value>> {
    let runs = groups(&state).stop(&id).await?;
    for run in &runs {
        // A run that ended meanwhile needs no stopping.
        if let Err(error) = crate::run_operations::abort_http_run(&state.runtime, run).await {
            tracing::debug!(%error, %run, "group run was already over");
        }
    }
    Ok(Json(json!({ "stopped": runs.len() })))
}
