//! Operator CRUD and manual-trigger routes for recurring agent loops.

use axum::{
    extract::{Path, Query, State},
    Json,
};
use serde::{Deserialize, Deserializer, Serialize};

use rushdino_agent::{AgentLoop, AgentMessage, CreateAgentLoopInput, UpdateAgentLoopInput};
use rushdino_common::Result;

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
    let engine = state.engine()?;
    let items = engine.list_agent_loops(query.agent_id.as_deref()).await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

pub async fn create_loop(
    State(state): State<AppState>,
    Json(payload): Json<CreateAgentLoopRequest>,
) -> Result<Json<AgentLoop>> {
    let engine = state.engine()?;
    let created = engine
        .create_agent_loop(CreateAgentLoopInput {
            agent_id: payload.agent_id,
            name: payload.name,
            prompt: payload.prompt,
            interval_secs: payload.interval_secs,
            cron_expr: payload.cron_expr,
            enabled: payload.enabled,
            model_tier: payload.model_tier,
        })
        .await?;
    Ok(Json(created))
}

pub async fn update_loop(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<UpdateAgentLoopRequest>,
) -> Result<Json<AgentLoop>> {
    let engine = state.engine()?;
    let updated = engine
        .update_agent_loop(
            &id,
            UpdateAgentLoopInput {
                name: payload.name,
                prompt: payload.prompt,
                interval_secs: payload.interval_secs,
                cron_expr: payload.cron_expr,
                enabled: payload.enabled,
                model_tier: payload.model_tier,
            },
        )
        .await?;
    Ok(Json(updated))
}

pub async fn delete_loop(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>> {
    let engine = state.engine()?;
    engine.delete_agent_loop(&id).await?;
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
