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

fn deserialize_double_option<'de, T, D>(
    deserializer: D,
) -> std::result::Result<Option<Option<T>>, D::Error>
where
    T: serde::Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    <Option<T> as serde::Deserialize>::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, Default, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateAgentLoopBody {
    pub agent_id: String,
    pub name: String,
    #[serde(default)]
    pub prompt: String,
    pub schedule_kind: Option<String>,
    pub run_at: Option<String>,
    pub after_seconds: Option<i64>,
    pub delivery_mode: Option<String>,
    pub skill_name: Option<String>,
    pub playbook_settings: Option<serde_json::Value>,
    pub parent_loop_id: Option<String>,
    pub max_rearms: Option<i64>,
    pub goal: Option<rushdino_agent::CreateAgentLoopGoalInput>,
    pub interval_secs: Option<i64>,
    pub cron_expr: Option<String>,
    pub enabled: Option<bool>,
    pub model_tier: Option<String>,
    pub timezone: Option<String>,
    pub quiet_if_empty: Option<bool>,
}

impl From<CreateAgentLoopBody> for CreateAgentLoopInput {
    fn from(body: CreateAgentLoopBody) -> Self {
        Self {
            agent_id: body.agent_id,
            name: body.name,
            prompt: body.prompt,
            schedule_kind: body.schedule_kind,
            run_at: body.run_at,
            after_seconds: body.after_seconds,
            delivery_mode: body.delivery_mode,
            skill_name: body.skill_name,
            playbook_settings: body.playbook_settings,
            parent_loop_id: body.parent_loop_id,
            max_rearms: body.max_rearms,
            goal: body.goal,
            interval_secs: body.interval_secs,
            cron_expr: body.cron_expr,
            enabled: body.enabled,
            model_tier: body.model_tier,
            timezone: body.timezone,
            quiet_if_empty: body.quiet_if_empty,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateAgentLoopBody {
    pub name: Option<String>,
    pub prompt: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub run_at: Option<Option<String>>,
    pub delivery_mode: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub skill_name: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub playbook_settings: Option<Option<serde_json::Value>>,
    pub max_rearms: Option<i64>,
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

impl From<UpdateAgentLoopBody> for UpdateAgentLoopInput {
    fn from(body: UpdateAgentLoopBody) -> Self {
        Self {
            name: body.name,
            prompt: body.prompt,
            run_at: body.run_at,
            delivery_mode: body.delivery_mode,
            skill_name: body.skill_name,
            playbook_settings: body.playbook_settings,
            max_rearms: body.max_rearms,
            interval_secs: body.interval_secs,
            cron_expr: body.cron_expr,
            enabled: body.enabled,
            model_tier: body.model_tier,
            timezone: body.timezone,
            quiet_if_empty: body.quiet_if_empty,
        }
    }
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

pub async fn get_loop(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<AgentLoop>> {
    Ok(Json(agent_workspace_service::get_loop(&state, &id).await?))
}

pub async fn create_loop(
    State(state): State<AppState>,
    Json(input): Json<CreateAgentLoopBody>,
) -> Result<Json<AgentLoop>> {
    Ok(Json(
        agent_workspace_service::create_loop(&state, input.into()).await?,
    ))
}

pub async fn update_loop(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(input): Json<UpdateAgentLoopBody>,
) -> Result<Json<AgentLoop>> {
    Ok(Json(
        agent_workspace_service::update_loop(&state, &id, input.into()).await?,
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
