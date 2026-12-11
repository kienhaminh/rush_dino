//! `/api/background-processes`: long-running commands an agent (or the operator) starts and
//! keeps working past (`rushdino process`, ADR 0060). The caller token decides what is seen.
use axum::{
    extract::{Path, Query, State},
    Json,
};
use rushdino_agent::{
    background_processes::{LogPage, LogQuery, ProcessView, WaitOutcome, WaitQuery},
    engine_background_processes::StartProcess,
};
use rushdino_common::Result;
use serde_json::{json, Value};

use crate::state::AppState;

pub async fn list(State(state): State<AppState>) -> Json<Value> {
    let items = state.runtime.background_processes().list(None);
    Json(json!({ "items": items }))
}

pub async fn start(
    State(state): State<AppState>,
    Json(request): Json<StartProcess>,
) -> Result<Json<Value>> {
    let engine = state.engine()?;
    let view = engine.start_background_process(None, request).await?;
    Ok(Json(serde_json::to_value(view).map_err(|e| {
        rushdino_common::AppError::Agent(e.to_string())
    })?))
}

pub async fn get(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ProcessView>> {
    Ok(Json(
        state
            .runtime
            .background_processes()
            .get_observed(None, &id)
            .await?,
    ))
}

pub async fn logs(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<LogQuery>,
) -> Result<Json<LogPage>> {
    Ok(Json(
        state
            .runtime
            .background_processes()
            .logs(None, &id, query)
            .await?,
    ))
}

pub async fn stop(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ProcessView>> {
    Ok(Json(
        state.runtime.background_processes().stop(None, &id).await?,
    ))
}

pub async fn wait(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(query): Json<WaitQuery>,
) -> Result<Json<WaitOutcome>> {
    Ok(Json(
        state
            .runtime
            .background_processes()
            .wait(None, &id, query)
            .await?,
    ))
}
