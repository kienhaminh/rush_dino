use axum::{extract::Path, extract::Query, extract::State, Json};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use tracing::debug;

use rushdino_agent::{epoch::EpochStatus, InputRequest, RunSnapshot, RunState};
use rushdino_common::{
    models::{Conversation, LOCAL_CONVERSATION_OWNER_ID},
    AppError, Result,
};
use rushdino_providers::catalog::context_budget;

use crate::{state::AppState, usage_pricing::compute_usage_costs};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationMetrics {
    pub compacted_at: Option<String>,
    pub provider: String,
    pub model: String,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub total_tokens: i64,
    pub cache_read_tokens: Option<i64>,
    pub cache_write_tokens: Option<i64>,
    pub context_tokens: Option<i64>,
    pub limit_tokens: Option<i64>,
    pub input_cost: f64,
    pub output_cost: f64,
    pub total_cost: f64,
    pub response_time_ms: Option<i64>,
    pub measured_at: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationDetail {
    pub id: String,
    pub project_id: Option<String>,
    pub messages: Vec<ConversationMessage>,
    pub pending_input_requests: Vec<InputRequest>,
    pub latest_metrics: Option<ConversationMetrics>,
    pub active_run: Option<RunSnapshot>,
    #[serde(flatten)]
    pub epoch: EpochStatus,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationMessage {
    #[serde(flatten)]
    pub message: rushdino_common::models::Message,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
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
    if source != "desktop" && source != "mobile" {
        return Err(AppError::Validation(
            "operator conversations must use the desktop or mobile source".to_owned(),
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
    engine
        .get_owned_conversation(LOCAL_CONVERSATION_OWNER_ID, &id)
        .await?;
    let refreshed = engine.refresh_conversation_prompt(&id).await?;
    let epoch = engine.conversation_epoch_status(&id, false).await?;
    Ok(Json(RefreshConversationPromptResponse {
        status: if refreshed { "refreshed" } else { "unchanged" },
        epoch_id: epoch.epoch_id,
    }))
}

/// `?pending=true` adds `pendingChanges`, which rebuilds the next prompt to compare it.
#[derive(Debug, Default, serde::Deserialize)]
pub struct EpochQuery {
    #[serde(default)]
    pub pending: bool,
}

pub async fn get_conversation(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Query(query): Query<EpochQuery>,
) -> Result<Json<ConversationDetail>> {
    let engine = state.engine()?;
    let conversation = engine
        .get_owned_conversation(LOCAL_CONVERSATION_OWNER_ID, &id)
        .await?;
    let mut messages = engine.get_conversation_messages(&id).await?;
    if matches!(
        conversation.source.as_str(),
        "telegram" | "desktop" | "mobile"
    ) {
        crate::telegram::notifications::append_progress(state.pool().as_ref(), &id, &mut messages)
            .await?;
    }
    let projects: std::collections::HashMap<String, String> = sqlx::query(
        "SELECT run_id,project_id FROM runtime_run_projects WHERE origin_conversation_id=?",
    )
    .bind(&id)
    .fetch_all(state.pool().as_ref())
    .await?
    .into_iter()
    .flat_map(|row| {
        let run: String = row.get("run_id");
        let project: String = row.get("project_id");
        ["user", "ack", "result"].map(|phase| (format!("project-{phase}-{run}"), project.clone()))
    })
    .collect();
    let messages = messages
        .into_iter()
        .map(|message| ConversationMessage {
            project_id: projects.get(&message.id).cloned(),
            message,
        })
        .collect();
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
    // A Project-bound Studio session's work runs in the Project's Main.
    let active_run = match active_run {
        None if conversation.source == rushdino_agent::studios::STUDIO_SESSION_SOURCE => {
            engine.project_requests.open_studio_request(&id).await?
        }
        run => run,
    };
    let epoch = engine.conversation_epoch_status(&id, query.pending).await?;
    Ok(Json(ConversationDetail {
        id,
        project_id: conversation.project_id,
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
    let limit_tokens =
        Some(context_budget(&usage.model, engine.config().max_context_tokens) as i64);
    let (input_cost, output_cost) = compute_usage_costs(
        &usage.provider,
        &usage.model,
        usage.prompt_tokens,
        usage.completion_tokens,
    );
    let response_time_ms = engine
        .latest_run_timing_for_conversation(conversation_id)
        .await
        .unwrap_or_else(|err| {
            debug!("Could not fetch run timing for conversation {conversation_id}: {err}");
            None
        });
    Ok(Some(ConversationMetrics {
        compacted_at: usage.compacted_at,
        provider: usage.provider,
        model: usage.model,
        prompt_tokens: usage.prompt_tokens,
        completion_tokens: usage.completion_tokens,
        total_tokens: usage.total_tokens,
        cache_read_tokens: usage.cache_read_tokens,
        cache_write_tokens: usage.cache_write_tokens,
        context_tokens: usage.context_tokens,
        limit_tokens,
        input_cost,
        output_cost,
        total_cost: input_cost + output_cost,
        response_time_ms,
        measured_at: usage.created_at,
    }))
}
