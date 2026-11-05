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

pub async fn list(
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
) -> Json<Value> {
    let caller = agent.caller();
    let items = state.runtime.background_processes().list(caller.as_ref());
    Json(json!({ "items": items }))
}

pub async fn start(
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
    Json(request): Json<StartProcess>,
) -> Result<Json<Value>> {
    let caller = agent.caller();
    let engine = state.engine()?;
    if let (Some(caller), Some(_)) = (caller.as_ref(), request.operation_id.as_ref()) {
        return Ok(Json(
            engine.start_background_operation(caller, request).await?,
        ));
    }
    let view = engine
        .start_background_process(caller.as_ref(), request)
        .await?;
    Ok(Json(serde_json::to_value(view).map_err(|e| {
        rushdino_common::AppError::Agent(e.to_string())
    })?))
}

pub async fn get(
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
    Path(id): Path<String>,
) -> Result<Json<ProcessView>> {
    let caller = agent.caller();
    Ok(Json(
        state
            .runtime
            .background_processes()
            .get(caller.as_ref(), &id)?,
    ))
}

pub async fn logs(
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
    Path(id): Path<String>,
    Query(query): Query<LogQuery>,
) -> Result<Json<LogPage>> {
    let caller = agent.caller();
    Ok(Json(
        state
            .runtime
            .background_processes()
            .logs(caller.as_ref(), &id, query)
            .await?,
    ))
}

pub async fn stop(
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
    Path(id): Path<String>,
) -> Result<Json<ProcessView>> {
    let caller = agent.caller();
    Ok(Json(
        state
            .runtime
            .background_processes()
            .stop(caller.as_ref(), &id)
            .await?,
    ))
}

pub async fn wait(
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
    Path(id): Path<String>,
    Json(query): Json<WaitQuery>,
) -> Result<Json<WaitOutcome>> {
    let caller = agent.caller();
    Ok(Json(
        state
            .runtime
            .background_processes()
            .wait(caller.as_ref(), &id, query)
            .await?,
    ))
}
