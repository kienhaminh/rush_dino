use axum::{extract::State, Json};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use rushdino_common::models::{DESKTOP_CONVERSATION_ID, LOCAL_CONVERSATION_OWNER_ID};
use rushdino_common::{AppError, Result};

use crate::state::AppState;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChatRequest {
    pub message: String,
    pub profile_id: Option<String>,
    pub model: Option<String>,
    pub thinking_mode: Option<rushdino_providers::types::ThinkingLevel>,
    #[serde(default)]
    pub conversation_id: Option<String>,
}

/// Normal completed response.
#[derive(Debug, Serialize)]
pub struct ChatResponse {
    pub run_id: String,
    pub conversation_id: String,
    pub content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rich_content: Option<rushdino_common::RichContent>,
    pub finish_reason: String,
    pub tool_calls: Vec<rushdino_common::models::ToolCall>,
    /// Always `"completed"`: the response is sent when the run ends.
    pub status: String,
}

pub async fn chat(
    State(state): State<AppState>,
    Json(request): Json<ChatRequest>,
) -> Result<Json<ChatResponse>> {
    let started = std::time::Instant::now();
    let engine = state.engine()?;
    let conversation_id = request
        .conversation_id
        .as_deref()
        .filter(|id| !id.trim().is_empty())
        .unwrap_or(DESKTOP_CONVERSATION_ID);
    engine
        .get_owned_conversation(LOCAL_CONVERSATION_OWNER_ID, conversation_id)
        .await?;
    crate::input_guard::validate_inbound_text(&request.message)?;

    let overrides = crate::run_overrides::resolve_runtime_run_overrides(
        &state.runtime,
        request.profile_id,
        request.model,
        request.thinking_mode,
    )
    .await?;
    let session_id = Uuid::new_v4().to_string();
    let (run, result_rx) = engine
        .submit_http_run_with_overrides(&session_id, conversation_id, &request.message, overrides)
        .await?;
    let admitted_us = started.elapsed().as_micros() as u64;
    let output = result_rx
        .await
        .map_err(|err| AppError::Agent(format!("run result channel dropped: {err}")))?
        .map_err(AppError::Agent)?;
    let response = output.response;
    tracing::info!(target: "rushdino_latency", run_id = %run.id,
        trace_id = run.trace_id.as_deref().unwrap_or(""), admitted_us,
        elapsed_us = started.elapsed().as_micros() as u64, "http_chat_latency");

    Ok(Json(ChatResponse {
        run_id: run.id,
        conversation_id: run
            .conversation_id
            .unwrap_or_else(|| conversation_id.to_owned()),
        content: response.content,
        rich_content: response.rich_content,
        finish_reason: response.finish_reason,
        tool_calls: response.tool_calls,
        status: "completed".to_owned(),
    }))
}
