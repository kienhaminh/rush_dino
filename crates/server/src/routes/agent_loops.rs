//! Operator CRUD and manual-trigger routes for recurring agent loops.

use axum::{
    extract::{Path, Query, State},
    Json,
};
use serde::{Deserialize, Serialize};

use rushdino_agent::{AgentLoop, AgentMessage, CreateAgentLoopInput, UpdateAgentLoopInput};
use rushdino_common::Result;

use crate::{
    agent_workspace_service,
    routes::common::{DeleteAck, LimitQuery},
    state::AppState,
};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListAgentLoopsQuery {
    pub agent_id: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunAgentLoopResponse {
    #[serde(rename = "loop")]
    pub loop_item: AgentLoop,
    pub message: AgentMessage,
}

pub async fn list_loops(
    State(state): State<AppState>,
    Query(query): Query<ListAgentLoopsQuery>,
) -> Result<Json<serde_json::Value>> {
    let items = agent_workspace_service::list_loops(&state, query.agent_id.as_deref()).await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

pub async fn create_loop(
    State(state): State<AppState>,
    Json(input): Json<CreateAgentLoopInput>,
) -> Result<Json<AgentLoop>> {
    Ok(Json(
        agent_workspace_service::create_loop(&state, input).await?,
    ))
}

pub async fn update_loop(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(input): Json<UpdateAgentLoopInput>,
) -> Result<Json<AgentLoop>> {
    Ok(Json(
        agent_workspace_service::update_loop(&state, &id, input).await?,
    ))
}

pub async fn delete_loop(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<DeleteAck>> {
    agent_workspace_service::delete_loop(&state, &id).await?;
    Ok(Json(DeleteAck::new(id)))
}

pub async fn run_loop(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<RunAgentLoopResponse>> {
    let engine = state.engine()?;
    let (loop_item, message) = engine.run_agent_loop_now(&id).await?;
    Ok(Json(RunAgentLoopResponse { loop_item, message }))
}

pub async fn list_loop_runs(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Query(query): Query<LimitQuery>,
) -> Result<Json<serde_json::Value>> {
    let items =
        agent_workspace_service::list_loop_runs(&state, &id, query.limit.unwrap_or(20)).await?;
    Ok(Json(serde_json::json!({ "items": items })))
}
