use axum::{
    extract::{Path, Query, State},
    Json,
};
use rushdino_providers::types::ThinkingLevel;
use serde::{Deserialize, Serialize};

use rushdino_agent::{
    sessions::{SessionDetail, SessionSummary},
    RunKind, RunListFilter, RunSnapshot, RunState,
};
use rushdino_common::{AppError, Result};

use crate::{
    run_operations::{
        self, abort_http_run, list_background_runs as list_background, list_runs as list_run_items,
        start_run, GetRunInput, RunOperationStatus, StartRunInput, WaitRunInput, WaitUntil,
    },
    state::AppState,
};

#[derive(Debug, Clone, Copy, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ApiThinkingLevel {
    Off,
    Minimal,
    Low,
    Medium,
    High,
    Xhigh,
    Max,
    Adaptive,
}

impl From<ApiThinkingLevel> for ThinkingLevel {
    fn from(value: ApiThinkingLevel) -> Self {
        match value {
            ApiThinkingLevel::Off => Self::Off,
            ApiThinkingLevel::Minimal => Self::Minimal,
            ApiThinkingLevel::Low => Self::Low,
            ApiThinkingLevel::Medium => Self::Medium,
            ApiThinkingLevel::High => Self::High,
            ApiThinkingLevel::Xhigh => Self::Xhigh,
            ApiThinkingLevel::Max => Self::Max,
            ApiThinkingLevel::Adaptive => Self::Adaptive,
        }
    }
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateRunRequest {
    pub message: String,
    #[serde(default)]
    pub skill_names: Vec<String>,
    pub session_id: Option<String>,
    pub conversation_id: Option<String>,
    #[serde(alias = "profile_id")]
    pub profile_id: Option<String>,
    pub model: Option<String>,
    #[serde(alias = "thinking_mode")]
    pub thinking_mode: Option<ApiThinkingLevel>,
    #[serde(alias = "request_id")]
    pub request_id: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RunsQuery {
    pub kind: Option<RunKind>,
    pub state: Option<RunState>,
    pub source: Option<String>,
    pub session_id: Option<String>,
    pub conversation_id: Option<String>,
    pub limit: Option<i64>,
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct WaitQuery {
    pub timeout_ms: Option<u64>,
    pub require_terminal: Option<bool>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SteerRunRequest {
    pub message: String,
    pub request_id: String,
}

async fn record_operator_reply(state: &AppState, conv_id: &str, message: &str) -> Result<()> {
    let conversations = rushdino_agent::conversation::ConversationManager::new(state.pool())
        .with_commit_notifier(state.runtime.agent_runtime().commit_notifier());
    conversations
        .save_message(
            conv_id,
            &rushdino_common::models::Message::new(
                uuid::Uuid::new_v4().to_string(),
                rushdino_common::models::Role::User,
                message.trim(),
            ),
        )
        .await
}

/// Answers what waits in `conv_id` with the operator's chat message (see
/// [`crate::question_reply::answer_waiting_request`]) and keeps the message in the chat.
async fn answer_waiting_request(
    state: &AppState,
    conv_id: &str,
    message: &str,
) -> Result<Option<rushdino_agent::InputRequest>> {
    let answered = crate::question_reply::answer_waiting_request(state, conv_id, message).await?;
    if answered.is_some() {
        record_operator_reply(state, conv_id, message).await?;
    }
    Ok(answered)
}

pub async fn steer_run(
    Path(run_id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<SteerRunRequest>,
) -> Result<Json<RunSnapshot>> {
    crate::input_guard::validate_inbound_text(&payload.message)?;
    let engine = state.engine()?;
    let run = state.runtime.agent_runtime().get_run(&run_id).await?;
    if let Some(conv_id) = run.conversation_id.as_deref() {
        if answer_waiting_request(&state, conv_id, &payload.message)
            .await?
            .is_some()
        {
            return Ok(Json(state.runtime.agent_runtime().get_run(&run_id).await?));
        }
    }
    Ok(Json(
        engine
            .steer_run(&run_id, &payload.request_id, &payload.message)
            .await?,
    ))
}

pub async fn create_run(
    State(state): State<AppState>,
    Json(payload): Json<CreateRunRequest>,
) -> Result<Json<RunSnapshot>> {
    let started = std::time::Instant::now();
    let conv_id = payload
        .conversation_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .unwrap_or(rushdino_common::models::DESKTOP_CONVERSATION_ID);
    if !payload.message.trim().is_empty()
        && state
            .input_gate
            .list_pending_for_conversation(conv_id)
            .iter()
            .any(|req| req.computer.is_none())
    {
        crate::input_guard::validate_inbound_text(&payload.message)?;
        let engine = state.engine()?;
        engine
            .get_owned_conversation(
                rushdino_common::models::LOCAL_CONVERSATION_OWNER_ID,
                conv_id,
            )
            .await?;
        if let Some(resolved_req) =
            answer_waiting_request(&state, conv_id, &payload.message).await?
        {
            if let Some(rid) = resolved_req.run_id.as_deref() {
                if let Ok(snapshot) = state.runtime.agent_runtime().get_run(rid).await {
                    return Ok(Json(snapshot));
                }
            }
            let now = chrono::Utc::now().to_rfc3339();
            return Ok(Json(RunSnapshot {
                id: resolved_req
                    .run_id
                    .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
                kind: RunKind::Assistant,
                state: RunState::Completed,
                source: Some("desktop".to_owned()),
                session_id: Some(resolved_req.session_id),
                conversation_id: Some(conv_id.to_owned()),
                title: "Answer".to_owned(),
                input_text: Some(payload.message.trim().to_owned()),
                output_text: None,
                provider: String::new(),
                model: String::new(),
                fallback_profile_id: None,
                queue_position: None,
                active_tool: None,
                abort_requested: false,
                policy: Default::default(),
                error: None,
                trace_id: None,
                created_at: now.clone(),
                started_at: Some(now.clone()),
                completed_at: Some(now.clone()),
                updated_at: now,
                parent_session_id: None,
                parent_run_id: None,
                parent_title: None,
                summary: None,
                selected_skills: Vec::new(),
                plan: Vec::new(),
            }));
        }
    }
    // Legacy HTTP normalized selections before admission; command arguments remain strict.
    let mut seen_skills = std::collections::HashSet::new();
    let skill_names = payload
        .skill_names
        .into_iter()
        .filter(|name| seen_skills.insert(name.clone()))
        .collect();
    let run = start_run(
        &state,
        payload.request_id,
        StartRunInput {
            message: payload.message,
            conversation_id: payload.conversation_id,
            session_id: payload.session_id,
            profile_id: payload.profile_id,
            model: payload.model,
            thinking_mode: payload.thinking_mode.map(Into::into),
            skill_names,
        },
        None,
    )
    .await?;
    tracing::info!(target: "rushdino_latency", run_id = %run.id,
        elapsed_us = started.elapsed().as_micros() as u64, "http_run_admission_latency");
    Ok(Json(run))
}

pub async fn list_runs(
    Query(query): Query<RunsQuery>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>> {
    let filter = RunListFilter {
        kind: query.kind,
        state: query.state,
        source: query.source,
        session_id: query.session_id,
        conversation_id: query.conversation_id,
        reach: Some(rushdino_agent::caller::SessionReach::of(None)),
        limit: query.limit.unwrap_or(50),
    };
    let items = list_run_items(&state, filter).await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

pub async fn get_run(
    Path(run_id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<rushdino_agent::RunDetail>> {
    let op = run_operations::get(&state.runtime, None, GetRunInput { id: run_id.clone() }).await?;
    if op.status == RunOperationStatus::Unknown {
        return Err(AppError::Agent("run observation outcome is unknown".into()));
    }
    let engine = state.engine()?;
    let detail = engine.get_run_detail(&run_id, 100, None).await?;
    Ok(Json(detail))
}

pub async fn abort_run(
    Path(run_id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<RunSnapshot>> {
    Ok(Json(abort_http_run(&state.runtime, &run_id).await?))
}

pub async fn wait_for_run(
    Path(run_id): Path<String>,
    Query(query): Query<WaitQuery>,
    State(state): State<AppState>,
) -> Result<Json<RunSnapshot>> {
    let until = if query.require_terminal.unwrap_or(false) {
        WaitUntil::Terminal
    } else {
        WaitUntil::Actionable
    };
    let op = run_operations::wait(
        &state.runtime,
        None,
        WaitRunInput {
            id: run_id,
            until,
            timeout_ms: query.timeout_ms.unwrap_or(25_000),
        },
    )
    .await?;
    let snapshot = op
        .snapshot
        .ok_or_else(|| AppError::Agent("run wait outcome is unknown".into()))?;
    Ok(Json(snapshot))
}

pub async fn list_session_runs(
    Path(session_id): Path<String>,
    Query(query): Query<RunsQuery>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>> {
    let engine = state.engine()?;
    let items = engine
        .session_runs(&session_id, None, query.limit.unwrap_or(20))
        .await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

// ---- Background Runs ------------------------------------------------------------------------

pub async fn list_background_runs(
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>> {
    let items = list_background(&state).await?;
    Ok(Json(serde_json::json!({"items": items})))
}

// ---- Sessions -------------------------------------------------------------------------------

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionsResponse {
    pub items: Vec<SessionSummary>,
}

pub async fn list_sessions(State(state): State<AppState>) -> Result<Json<SessionsResponse>> {
    let items = state.engine()?.list_sessions(None).await?;
    Ok(Json(SessionsResponse { items }))
}

pub async fn get_session(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<SessionDetail>> {
    Ok(Json(state.engine()?.session_detail(&id, None).await?))
}

#[derive(Debug, Default, Deserialize)]
pub struct ExportQuery {
    /// A bot's id or slug: only the conversations it works in.
    pub bot: Option<String>,
    /// RFC 3339: activity from this instant on.
    pub since: Option<String>,
    /// RFC 3339: activity before this instant.
    pub until: Option<String>,
}

/// Every chat with activity in the range as JSON Lines (`chat_export`), streamed one
/// conversation at a time. `x-rushdino-chats` says how many lines follow.
pub async fn export_sessions(
    Query(query): Query<ExportQuery>,
    State(state): State<AppState>,
) -> Result<axum::response::Response> {
    use axum::{
        body::{Body, Bytes},
        http::{header, HeaderValue},
    };
    use futures::StreamExt as _;

    let bot =
        crate::agent_workspace_service::optional_bot_filter(&state, query.bot.as_deref()).await?;
    let filter =
        crate::chat_export::Filter::new(bot, query.since.as_deref(), query.until.as_deref())?;
    let pool = state.pool();
    let bots = crate::chat_export::Bots::load(&pool).await?;
    let chats = crate::chat_export::chats(&pool, &filter, &bots).await?;
    let count = chats.len();
    let shared = std::sync::Arc::new((pool, filter, bots));
    let lines = futures::stream::iter(chats).then(move |chat| {
        let shared = shared.clone();
        async move {
            let (pool, filter, bots) = shared.as_ref();
            crate::chat_export::line(pool, &chat, filter, bots)
                .await
                .map(Bytes::from)
                .map_err(std::io::Error::other)
        }
    });
    let mut response = axum::response::Response::new(Body::from_stream(lines));
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/x-ndjson; charset=utf-8"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    headers.insert(crate::chat_export::COUNT_HEADER, HeaderValue::from(count));
    Ok(response)
}

pub async fn reset_session(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<SessionSummary>> {
    Ok(Json(
        state.engine()?.reset_session_summary(&id, None).await?,
    ))
}
