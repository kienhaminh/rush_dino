use axum::{extract::State, Json};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use rushdino_common::models::{DESKTOP_CONVERSATION_ID, LOCAL_CONVERSATION_OWNER_ID};
use rushdino_common::{AppError, Result};
use rushdino_security::{
    taint::TaintLevel,
    validation::{check_body_size, scan_prompt_injection},
};

use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct ChatRequest {
    pub message: String,
    #[serde(default, rename = "permission_policy", alias = "permissionPolicy")]
    pub _permission_policy: rushdino_agent::caller::PermissionPolicy,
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
    // Layer 4d: enforce message size limit.
    check_body_size(request.message.len())
        .map_err(|e| AppError::Validation(format!("message too large: {e}")))?;

    // Layer 4a: scan for prompt injection before forwarding to the agent.
    let scan = scan_prompt_injection(&request.message);
    if scan.taint >= TaintLevel::Malicious {
        tracing::warn!(
            score = scan.score,
            matched = ?scan.matched,
            "prompt injection detected in HTTP chat request — rejecting"
        );
        return Err(AppError::Validation(format!(
            "message rejected: prompt injection detected (score={:.2})",
            scan.score
        )));
    }
    if scan.taint == TaintLevel::Suspicious {
        tracing::warn!(
            score = scan.score,
            matched = ?scan.matched,
            "suspicious prompt injection signal — proceeding with caution"
        );
    }

    let overrides = crate::run_overrides::resolve_run_overrides(
        &state,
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
