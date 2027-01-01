//! Endpoints for starting, inspecting, and aborting bot runs uniformly across all bots.
use axum::{
    Json,
    extract::{Path, State},
};
use rushdino_common::{AppError, Result, constants::MAIN_BOT_ID, models::DESKTOP_CONVERSATION_ID};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    runtime::{run_turn, start_or_steer, steer_run},
    state::AppState,
};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CreateRunRequest {
    pub message: String,
    #[serde(default)]
    pub conversation_id: Option<String>,
    #[serde(default)]
    pub bot_id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct SyncChatRequest {
    pub message: String,
    #[serde(default)]
    pub conversation_id: Option<String>,
    #[serde(default)]
    pub bot_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SteerRequest {
    pub message: String,
}

pub(crate) async fn create(
    State(state): State<AppState>,
    Json(payload): Json<CreateRunRequest>,
) -> Result<Json<Value>> {
    let conversation_id = resolve_conversation_id(payload.conversation_id.as_deref());
    let bot_id = resolve_bot_id(payload.bot_id.as_deref());
    let response = start_or_steer(state, bot_id, conversation_id, payload.message).await?;
    Ok(Json(run_response_json(response.snapshot, response.steered)))
}

pub(crate) async fn steer(
    Path(run_id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<SteerRequest>,
) -> Result<Json<Value>> {
    let response = steer_run(state, run_id, payload.message).await?;
    Ok(Json(run_response_json(response.snapshot, response.steered)))
}

fn run_response_json(snapshot: crate::runtime::RunSnapshot, steered: bool) -> Value {
    let mut val = serde_json::to_value(snapshot).unwrap_or_default();
    if let Some(obj) = val.as_object_mut() {
        obj.insert("steered".to_owned(), Value::Bool(steered));
    }
    val
}

pub(crate) async fn get(
    Path(run_id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    let snapshot = state
        .bus
        .get_run(&run_id)
        .ok_or_else(|| AppError::NotFound(format!("run '{run_id}' not found")))?;
    Ok(Json(json!({
        "snapshot": snapshot,
        "events": [],
    })))
}

pub(crate) async fn abort(
    Path(run_id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    let snapshot = state
        .bus
        .abort_run(&run_id)
        .ok_or_else(|| AppError::NotFound(format!("run '{run_id}' not found")))?;
    Ok(Json(serde_json::to_value(snapshot).unwrap_or_default()))
}

pub(crate) async fn chat(
    State(state): State<AppState>,
    Json(payload): Json<SyncChatRequest>,
) -> Result<Json<Value>> {
    let conversation_id = resolve_conversation_id(payload.conversation_id.as_deref());
    let bot_id = resolve_bot_id(payload.bot_id.as_deref());
    let (snapshot, outcome) = run_turn(
        state,
        bot_id.clone(),
        conversation_id.clone(),
        payload.message,
    )
    .await?;
    Ok(Json(json!({
        "run_id": snapshot.id,
        "bot_id": bot_id,
        "conversation_id": conversation_id,
        "content": outcome.response.content,
        "rich_content": outcome.response.rich_content,
        "finish_reason": outcome.response.finish_reason,
        "tool_calls": outcome.response.tool_calls,
        "status": "completed",
    })))
}

fn resolve_conversation_id(raw: Option<&str>) -> String {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DESKTOP_CONVERSATION_ID)
        .to_owned()
}

fn resolve_bot_id(raw: Option<&str>) -> String {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(MAIN_BOT_ID)
        .to_owned()
}
