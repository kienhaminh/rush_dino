//! Operator CRUD and manual-trigger routes for recurring agent loops.

use axum::{
    extract::{Path, Query, State},
    Json,
};
use serde::{Deserialize, Deserializer, Serialize};

use rushdino_agent::{
    AgentLoop, AgentLoopStore, AgentMessage, CreateAgentLoopInput, UpdateAgentLoopInput,
};
use rushdino_common::Result;

use crate::agent_workspace_service::offline_agent_manager;
use crate::state::AppState;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListAgentLoopsQuery {
    pub agent_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateAgentLoopRequest {
    pub agent_id: String,
    pub name: String,
    pub prompt: String,
    pub interval_secs: Option<i64>,
    pub cron_expr: Option<String>,
    pub enabled: Option<bool>,
    pub model_tier: Option<String>,
    pub timezone: Option<String>,
    pub quiet_if_empty: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateAgentLoopRequest {
    pub name: Option<String>,
    pub prompt: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub interval_secs: Option<Option<i64>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub cron_expr: Option<Option<String>>,
    pub enabled: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub model_tier: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub timezone: Option<Option<String>>,
    pub quiet_if_empty: Option<bool>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunAgentLoopResponse {
    #[serde(rename = "loop")]
    pub loop_item: AgentLoop,
    pub message: AgentMessage,
}

fn deserialize_double_option<'de, T, D>(
    deserializer: D,
) -> std::result::Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

pub async fn list_loops(
    State(state): State<AppState>,
    Query(query): Query<ListAgentLoopsQuery>,
) -> Result<Json<serde_json::Value>> {
    let items = match state.engine_opt() {
        Some(engine) => engine.list_agent_loops(query.agent_id.as_deref()).await?,
        None => {
            AgentLoopStore::new(state.pool())
                .list(query.agent_id.as_deref())
                .await?
        }
    };
    Ok(Json(serde_json::json!({ "items": items })))
}

pub async fn create_loop(
    State(state): State<AppState>,
    Json(payload): Json<CreateAgentLoopRequest>,
) -> Result<Json<AgentLoop>> {
    let input = CreateAgentLoopInput {
        agent_id: payload.agent_id,
        name: payload.name,
        prompt: payload.prompt,
        interval_secs: payload.interval_secs,
        cron_expr: payload.cron_expr,
        enabled: payload.enabled,
        model_tier: payload.model_tier,
        timezone: payload.timezone,
        quiet_if_empty: payload.quiet_if_empty,
    };
    let created = match state.engine_opt() {
        Some(engine) => engine.create_agent_loop(input).await?,
        None => {
            let manager = offline_agent_manager(&state).await?;
            AgentLoopStore::new(state.pool())
                .create(&manager, input, chrono::Utc::now())
                .await?
        }
    };
    Ok(Json(created))
}

pub async fn update_loop(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<UpdateAgentLoopRequest>,
) -> Result<Json<AgentLoop>> {
    let input = UpdateAgentLoopInput {
        name: payload.name,
        prompt: payload.prompt,
        interval_secs: payload.interval_secs,
        cron_expr: payload.cron_expr,
        enabled: payload.enabled,
        model_tier: payload.model_tier,
        timezone: payload.timezone,
        quiet_if_empty: payload.quiet_if_empty,
    };
    let updated = match state.engine_opt() {
        Some(engine) => engine.update_agent_loop(&id, input).await?,
        None => {
            AgentLoopStore::new(state.pool())
                .update(&id, input, chrono::Utc::now())
                .await?
        }
    };
    Ok(Json(updated))
}

pub async fn delete_loop(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>> {
    match state.engine_opt() {
        Some(engine) => engine.delete_agent_loop(&id).await?,
        None => AgentLoopStore::new(state.pool()).delete(&id).await?,
    }
    Ok(Json(serde_json::json!({ "deleted": true, "id": id })))
}

pub async fn run_loop(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<RunAgentLoopResponse>> {
    let engine = state.engine()?;
    let (loop_item, message) = engine.run_agent_loop_now(&id).await?;
    Ok(Json(RunAgentLoopResponse { loop_item, message }))
}

#[derive(Debug, Deserialize)]
pub struct ListLoopRunsQuery {
    pub limit: Option<i64>,
}

pub async fn list_loop_runs(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Query(query): Query<ListLoopRunsQuery>,
) -> Result<Json<serde_json::Value>> {
    let limit = query.limit.unwrap_or(20);
    let items = match state.engine_opt() {
        Some(engine) => engine.list_agent_loop_runs(&id, limit).await?,
        None => AgentLoopStore::new(state.pool()).list_runs(&id, limit).await?,
    };
    Ok(Json(serde_json::json!({ "items": items })))
}
