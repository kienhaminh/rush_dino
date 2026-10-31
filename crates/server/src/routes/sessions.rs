use axum::{
    extract::{Path, Query, State},
    http::HeaderMap,
    Json,
};
use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};

use rushdino_agent::caller::{Caller, CALLER_HEADER};
use rushdino_common::{AppError, Result};
use rushdino_providers::catalog::context_budget;

use crate::state::AppState;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionContextWindowSummary {
    pub provider: Option<String>,
    pub model: Option<String>,
    pub limit_tokens: Option<u32>,
    pub prompt_tokens: Option<i64>,
    pub completion_tokens: Option<i64>,
    pub total_tokens: Option<i64>,
    pub usage_ratio: Option<f64>,
    pub measured_at: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSummary {
    pub id: String,
    pub title: String,
    pub created_at: String,
    pub updated_at: String,
    pub archived_at: Option<String>,
    pub status: String,
    pub message_count: usize,
    pub last_role: Option<String>,
    pub last_message_preview: Option<String>,
    pub active_run_count: usize,
    pub queued_run_count: usize,
    pub last_run_id: Option<String>,
    pub context_window: SessionContextWindowSummary,
    /// `project` for a session of a Project, `global` for a general one (ADR 0049).
    pub layer: &'static str,
    pub project_id: Option<String>,
    pub project_name: Option<String>,
}

/// `GET /api/sessions` filters: one Project's sessions, or only general ones.
#[derive(Debug, Default, Deserialize)]
pub struct SessionsQuery {
    pub project: Option<String>,
    #[serde(default)]
    pub global: bool,
}

/// The Project an agent calling through the CLI works in; it sees only that Project's sessions
/// and general ones.
fn caller_project(headers: &HeaderMap) -> Option<String> {
    headers
        .get(CALLER_HEADER)
        .and_then(|value| value.to_str().ok())
        .and_then(Caller::decode)
        .and_then(|caller| caller.project)
}

/// Whether a session of `project` is visible from `scope` (a calling agent's Project, if any).
fn visible(project: Option<&str>, scope: Option<&str>) -> bool {
    match (project, scope) {
        (Some(project), Some(scope)) => project == scope,
        _ => true,
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionDetail {
    pub session: SessionSummary,
    pub messages: Vec<rushdino_common::models::Message>,
    #[serde(flatten)]
    pub epoch: rushdino_agent::epoch::EpochStatus,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionsResponse {
    pub items: Vec<SessionSummary>,
}

pub async fn list_sessions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(filter): Query<SessionsQuery>,
) -> Result<Json<SessionsResponse>> {
    let engine = state.engine()?;
    let scope = caller_project(&headers);
    let conversations = engine.list_conversations().await?;
    let mut items = Vec::with_capacity(conversations.len());
    for conversation in conversations {
        let project = conversation.project_id.as_deref();
        let wanted = match (&filter.project, filter.global) {
            (_, true) => project.is_none(),
            (Some(wanted), false) => project == Some(wanted.as_str()),
            (None, false) => true,
        };
        if wanted && visible(project, scope.as_deref()) {
            items.push(build_session_summary(state.clone(), &conversation.id).await?);
        }
    }
    Ok(Json(SessionsResponse { items }))
}

pub async fn get_session(
    Path(id): Path<String>,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<super::conversations::EpochQuery>,
) -> Result<Json<SessionDetail>> {
    let engine = state.engine()?;
    let session = build_session_summary(state, &id).await?;
    if !visible(
        session.project_id.as_deref(),
        caller_project(&headers).as_deref(),
    ) {
        return Err(AppError::NotFound("session not found".into()));
    }
    let messages = engine.get_conversation_messages(&id).await?;
    let epoch = engine.conversation_epoch_status(&id, query.pending).await?;
    Ok(Json(SessionDetail {
        session,
        messages,
        epoch,
    }))
}

pub async fn reset_session(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<SessionSummary>> {
    let engine = state.engine()?;
    engine.reset_session(&id).await?;
    Ok(Json(build_session_summary(state, &id).await?))
}

async fn build_session_summary(state: AppState, conversation_id: &str) -> Result<SessionSummary> {
    let engine = state.engine()?;
    let conversation = engine.get_session_record(conversation_id).await?;
    let messages = engine
        .get_conversation_messages(conversation_id)
        .await
        .unwrap_or_default();
    let runs = engine
        .list_session_runs(conversation_id, 10)
        .await
        .unwrap_or_default();
    let active_run_count = runs
        .iter()
        .filter(|run| {
            matches!(
                run.state,
                rushdino_agent::RunState::Running
                    | rushdino_agent::RunState::AwaitingApproval
                    | rushdino_agent::RunState::AwaitingInput
            )
        })
        .count();
    let queued_run_count = runs
        .iter()
        .filter(|run| run.state == rushdino_agent::RunState::Queued)
        .count();
    let last_message = messages.last();
    let latest_run = runs.first();
    // Usage metrics are stored under the run's conversation UUID, which may differ
    // from the session ID (e.g. "main"). Fall back to the session ID if no run exists.
    let usage_conversation_id = latest_run
        .and_then(|r| r.conversation_id.as_deref())
        .unwrap_or(conversation_id);
    let latest_usage = engine
        .latest_usage_metric(usage_conversation_id)
        .await
        .ok()
        .flatten();
    let model = latest_usage
        .as_ref()
        .map(|usage| usage.model.clone())
        .or_else(|| latest_run.map(|run| run.model.clone()));
    let provider = latest_usage
        .as_ref()
        .map(|usage| usage.provider.clone())
        .or_else(|| latest_run.map(|run| run.provider.clone()));
    let limit_tokens = model
        .as_deref()
        .map(|model| context_budget(model, engine.config().max_context_tokens) as u32);
    let prompt_tokens = latest_usage.as_ref().map(|usage| usage.prompt_tokens);
    let completion_tokens = latest_usage.as_ref().map(|usage| usage.completion_tokens);
    let total_tokens = latest_usage.as_ref().map(|usage| usage.total_tokens);
    let usage_ratio = match (prompt_tokens, limit_tokens) {
        (Some(prompt), Some(limit)) if limit > 0 => Some(prompt as f64 / f64::from(limit)),
        _ => None,
    };
    let now = Utc::now();
    let status = if conversation.archived_at.is_some() {
        "archived"
    } else if runs
        .iter()
        .any(|run| run.state == rushdino_agent::RunState::AwaitingInput)
    {
        "awaiting_input"
    } else if runs
        .iter()
        .any(|run| run.state == rushdino_agent::RunState::Blocked)
    {
        "blocked"
    } else if active_run_count > 0
        || now - conversation.conversation.updated_at <= Duration::minutes(30)
    {
        "active"
    } else {
        "idle"
    };

    let project_id = conversation.conversation.project_id.clone();
    let project_name = match &project_id {
        Some(project_id) => {
            sqlx::query_scalar("SELECT name FROM projects WHERE id=?")
                .bind(project_id)
                .fetch_optional(state.pool().as_ref())
                .await?
        }
        None => None,
    };
    Ok(SessionSummary {
        layer: if project_id.is_some() {
            "project"
        } else {
            "global"
        },
        project_id,
        project_name,
        id: conversation.conversation.id,
        title: conversation.conversation.title,
        created_at: conversation.conversation.created_at.to_rfc3339(),
        updated_at: conversation.conversation.updated_at.to_rfc3339(),
        archived_at: conversation.archived_at.map(|value| value.to_rfc3339()),
        status: status.to_owned(),
        message_count: messages.len(),
        last_role: last_message.map(|message| format!("{:?}", message.role).to_lowercase()),
        last_message_preview: last_message.map(|message| truncate_preview(&message.content)),
        active_run_count,
        queued_run_count,
        last_run_id: latest_run.map(|run| run.id.clone()),
        context_window: SessionContextWindowSummary {
            provider,
            model,
            limit_tokens,
            prompt_tokens,
            completion_tokens,
            total_tokens,
            usage_ratio,
            measured_at: latest_usage.map(|usage| usage.created_at),
        },
    })
}

pub async fn list_agent_sessions(State(state): State<AppState>) -> Result<Json<SessionsResponse>> {
    let engine = state.engine()?;
    let conversations = engine.list_agent_conversations().await?;
    let mut items = Vec::with_capacity(conversations.len());
    for conversation in conversations {
        items.push(build_session_summary(state.clone(), &conversation.id).await?);
    }
    Ok(Json(SessionsResponse { items }))
}

fn truncate_preview(content: &str) -> String {
    let trimmed = content.trim();
    let cut = rushdino_common::text::truncate_chars(trimmed, 100);
    if cut.len() == trimmed.len() {
        return trimmed.to_owned();
    }
    format!("{cut}...")
}
