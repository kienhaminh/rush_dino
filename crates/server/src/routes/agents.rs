use axum::{
    extract::{Path, State},
    Json,
};
use serde::Deserialize;

use rushdino_agent::{AssignmentRecord, PersistTeammateInput};
use rushdino_common::Result;

use crate::{
    agent_workspace_service::{self, AgentListItem, AgentRuntimeResponse},
    routes::common::DeleteAck,
    state::AppState,
};

pub async fn list_agents(State(state): State<AppState>) -> Result<Json<serde_json::Value>> {
    let items = agent_workspace_service::list_agents(&state).await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

/// GET /api/agents/main — return the primary `main` (`Dino`) bot from SQLite `bots`.
pub async fn get_main_agent(State(state): State<AppState>) -> Result<Json<AgentListItem>> {
    Ok(Json(agent_workspace_service::get_main_agent(&state).await?))
}

/// Clears an auto-pause and the Agent's consecutive-failure count.
pub async fn resume_agent(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<AgentListItem>> {
    Ok(Json(agent_workspace_service::resume_agent(&state, &id).await?))
}

pub async fn get_agent_runtime(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<AgentRuntimeResponse>> {
    Ok(Json(
        agent_workspace_service::get_agent_runtime(&state, &id).await?,
    ))
}

pub async fn delete_main_agent(State(state): State<AppState>) -> Result<Json<DeleteAck>> {
    let id = rushdino_agent::agent_manager::MAIN_BOT_ID;
    agent_workspace_service::delete_agent(&state, id).await?;
    Ok(Json(DeleteAck::new(id)))
}

pub async fn delete_agent(
    Path(agent_id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<DeleteAck>> {
    agent_workspace_service::delete_agent(&state, &agent_id).await?;
    Ok(Json(DeleteAck::new(agent_id)))
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AssignWorkRequest {
    pub message: String,
}

/// POST /api/agents — create or update a named peer bot in SQLite (`bots`).
/// With `create: true`, an existing id returns 409 instead of overwriting.
pub async fn persist_agent(
    State(state): State<AppState>,
    Json(input): Json<PersistTeammateInput>,
) -> Result<Json<AgentListItem>> {
    Ok(Json(
        agent_workspace_service::persist_agent(&state, input).await?,
    ))
}

/// POST /api/agents/:id/assign — persist work targeted at a named teammate.
pub async fn assign_agent_work(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<AssignWorkRequest>,
) -> Result<Json<AssignmentRecord>> {
    Ok(Json(
        agent_workspace_service::assign_agent_work(&state, id, payload.message).await?,
    ))
}

/// `POST /api/images`: generates one image as the calling agent, or for the operator.
pub async fn generate_image(
    State(state): State<AppState>,
    Json(request): Json<rushdino_agent::images::ImageRequest>,
) -> Result<Json<rushdino_agent::images::GeneratedImage>> {
    Ok(Json(state.engine()?.generate_image(request, None).await?))
}
