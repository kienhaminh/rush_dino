use std::{convert::Infallible, time::Duration};

use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderValue},
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
    Json,
};
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use tracing::debug;

use crate::state::AppState;
use rushdino_agent::{epoch::EpochStatus, InputRequest, RunSnapshot, RunState};
use rushdino_common::{
    models::{Conversation, LOCAL_CONVERSATION_OWNER_ID},
    AppError, Result,
};

pub use crate::conversation_updates::ConversationMetrics;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationDetail {
    pub id: String,
    pub messages: Vec<rushdino_common::models::Message>,
    pub pending_input_requests: Vec<InputRequest>,
    pub latest_metrics: Option<ConversationMetrics>,
    pub active_run: Option<RunSnapshot>,
    #[serde(flatten)]
    pub epoch: EpochStatus,
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateConversationRequest {
    pub title: Option<String>,
    pub source: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompactConversationRequest {}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactConversationResponse {
    pub status: &'static str,
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RefreshConversationPromptRequest {}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RefreshConversationPromptResponse {
    pub status: &'static str,
    pub epoch_id: Option<String>,
}

pub async fn list_conversations(State(state): State<AppState>) -> Result<Json<serde_json::Value>> {
    let engine = state.engine()?;
    let items = engine
        .list_owned_conversations(LOCAL_CONVERSATION_OWNER_ID)
        .await?;
    Ok(Json(serde_json::json!({"items": items})))
}

pub async fn create_conversation(
    State(state): State<AppState>,
    Json(request): Json<CreateConversationRequest>,
) -> Result<Json<Conversation>> {
    let source = request.source.as_deref().unwrap_or("desktop").trim();
    if source != "desktop" && source != "session" {
        return Err(AppError::Validation(
            "operator conversations must use the desktop or session source".to_owned(),
        ));
    }
    let title = request
        .title
        .as_deref()
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .unwrap_or("New conversation");
    let engine = state.engine()?;
    let conversation = engine
        .create_owned_conversation(LOCAL_CONVERSATION_OWNER_ID, source, title)
        .await?;
    Ok(Json(conversation))
}

pub async fn compact_conversation(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(_request): Json<CompactConversationRequest>,
) -> Result<Json<CompactConversationResponse>> {
    let engine = state.engine()?;
    engine
        .get_owned_conversation(LOCAL_CONVERSATION_OWNER_ID, &id)
        .await?;
    let overrides = crate::run_overrides::resolve_run_overrides(&state, None, None, None).await?;
    let provider = overrides.provider.ok_or_else(|| {
        AppError::Provider("A chat provider is required to compact this conversation.".to_owned())
    })?;
    let model = overrides.model.ok_or_else(|| {
        AppError::Provider("A chat model is required to compact this conversation.".to_owned())
    })?;
    let compacted = engine
        .compact_conversation(&id, provider.as_ref(), &model)
        .await?;
    Ok(Json(CompactConversationResponse {
        status: if compacted { "compacted" } else { "unchanged" },
    }))
}

pub async fn refresh_conversation_prompt(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(_request): Json<RefreshConversationPromptRequest>,
) -> Result<Json<RefreshConversationPromptResponse>> {
    let engine = state.engine()?;
    let (refreshed, epoch_id) = engine
        .refresh_conversation_prompt(LOCAL_CONVERSATION_OWNER_ID, &id)
        .await?;
    Ok(Json(RefreshConversationPromptResponse {
        status: if refreshed { "refreshed" } else { "unchanged" },
        epoch_id,
    }))
}

/// `?pending=true` adds `pendingChanges`, which rebuilds the next prompt to compare it.
#[derive(Debug, Default, serde::Deserialize)]
pub struct EpochQuery {
    #[serde(default)]
    pub pending: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdatesQuery {
    pub cursor: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MessagesQuery {
    pub before: String,
    pub limit: Option<usize>,
}

pub async fn get_updates(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Query(query): Query<UpdatesQuery>,
) -> Result<Json<crate::conversation_updates::ConversationUpdates>> {
    crate::conversation_updates::read_owned_updates(&state, &id, query.cursor.as_deref())
        .await
        .map(Json)
}

pub async fn get_events(Path(id): Path<String>, State(state): State<AppState>) -> Result<Response> {
    let notifications = crate::conversation_updates::owned_notifications(state, id).await?;
    let mut response = Sse::new(
        notifications.map(|()| Ok::<_, Infallible>(Event::default().event("changed").data("{}"))),
    )
    .keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("keepalive"),
    )
    .into_response();
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-cache, no-transform"),
    );
    response
        .headers_mut()
        .insert("x-accel-buffering", HeaderValue::from_static("no"));
    Ok(response)
}

pub async fn get_messages(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Query(query): Query<MessagesQuery>,
) -> Result<Json<crate::conversation_updates::ConversationMessages>> {
    crate::conversation_updates::read_owned_messages(
        &state,
        &id,
        &query.before,
        query.limit.unwrap_or(100),
    )
    .await
    .map(Json)
}

pub async fn get_conversation(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Query(query): Query<EpochQuery>,
) -> Result<Json<ConversationDetail>> {
    let engine = state.engine()?;
    engine
        .get_owned_conversation(LOCAL_CONVERSATION_OWNER_ID, &id)
        .await?;
    let messages = engine.display_conversation_messages(&id).await?;
    let pending_input_requests = state.input_gate.list_pending_for_conversation(&id).await;
    let latest_metrics = build_latest_metrics(&engine, &id).await.ok().flatten();
    let active_run = engine
        .list_session_runs(&id, 10)
        .await?
        .into_iter()
        .find(|run| {
            matches!(
                run.state,
                RunState::Running | RunState::AwaitingApproval | RunState::AwaitingInput
            )
        });
    let epoch = engine.conversation_epoch_status(&id, query.pending).await?;
    Ok(Json(ConversationDetail {
        id,
        messages,
        pending_input_requests,
        latest_metrics,
        active_run,
        epoch,
    }))
}

async fn build_latest_metrics(
    engine: &rushdino_agent::AgentEngine,
    conversation_id: &str,
) -> Result<Option<ConversationMetrics>> {
    let Some(usage) = engine.latest_usage_metric(conversation_id).await? else {
        return Ok(None);
    };
    let response_time_ms = engine
        .latest_run_timing_for_conversation(conversation_id)
        .await
        .unwrap_or_else(|err| {
            debug!("Could not fetch run timing for conversation {conversation_id}: {err}");
            None
        });
    Ok(Some(ConversationMetrics::from_usage(
        usage,
        response_time_ms,
        engine.config().max_context_tokens,
    )))
}
