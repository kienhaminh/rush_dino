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

use crate::state::AppState;
use rushdino_agent::{InputRequest, RunSnapshot};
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
    let overrides =
        crate::run_overrides::resolve_runtime_run_overrides(&state.runtime, None, None, None)
            .await?;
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
    let events = crate::conversation_updates::owned_events(state, id).await?;
    let mut response = Sse::new(events.map(|frame| {
        let event = match frame {
            crate::conversation_updates::ConversationEventFrame::Changed => {
                Event::default().event("changed").data("{}")
            }
            crate::conversation_updates::ConversationEventFrame::Delta(delta) => {
                let payload = serde_json::to_string(&delta).unwrap_or_else(|_| "{}".to_owned());
                Event::default().event("delta").data(payload)
            }
        };
        Ok::<_, Infallible>(event)
    }))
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
) -> Result<Json<ConversationDetail>> {
    let engine = state.engine()?;
    engine
        .get_owned_conversation(LOCAL_CONVERSATION_OWNER_ID, &id)
        .await?;
    let messages = engine.display_conversation_messages(&id).await?;
    let update_state = crate::conversation_updates::read_owned_state(&state, &id).await?;
    Ok(Json(ConversationDetail {
        id,
        messages,
        pending_input_requests: update_state.pending_input_requests,
        latest_metrics: update_state.latest_metrics,
        active_run: update_state.active_run,
    }))
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SearchRequest {
    pub args: serde_json::Value,
}

/// `POST /api/search/:kind`: operator-only search across memory and conversation history.
pub async fn run_search(
    Path(kind): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<SearchRequest>,
) -> Result<Json<serde_json::Value>> {
    let output = state
        .engine()?
        .run_operator_search(&kind, request.args)
        .await?;
    Ok(Json(
        serde_json::from_str(&output).unwrap_or(serde_json::Value::String(output)),
    ))
}
