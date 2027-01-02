//! REST endpoints for 3-Zone Machine-Wide Sandbox checkpoints, grants, and pending approvals.
use std::str::FromStr;

use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use rushdino_agent::{
    constants::{SANDBOX_CHECKPOINT_DEFAULT_LIMIT, SANDBOX_CHECKPOINT_MAX_LIMIT},
    sandbox::{GrantKind, GrantSource, NewGrant, PendingDecision},
};
use rushdino_common::{AppError, Result};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::state::AppState;

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ListCheckpointsQuery {
    pub limit: Option<usize>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct BotFilterQuery {
    pub bot: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CreateGrantRequest {
    #[serde(alias = "bot_id")]
    pub bot_id: String,
    pub kind: String,
    pub value: String,
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct DeleteGrantQuery {
    pub bot: String,
    pub kind: String,
    pub value: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct ResolvePendingRequest {
    pub decision: String,
}

pub(crate) async fn list_checkpoints(
    State(state): State<AppState>,
    Query(params): Query<ListCheckpointsQuery>,
) -> Result<Json<Value>> {
    let limit = params
        .limit
        .unwrap_or(SANDBOX_CHECKPOINT_DEFAULT_LIMIT)
        .clamp(1, SANDBOX_CHECKPOINT_MAX_LIMIT);
    let items = state.sandbox.list_checkpoints(limit).await?;
    Ok(Json(json!({ "items": items })))
}

pub(crate) async fn restore_checkpoint(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    let result = state.sandbox.restore_checkpoint(&id).await?;
    Ok(Json(serde_json::to_value(result).unwrap_or_default()))
}

pub(crate) async fn list_grants(
    State(state): State<AppState>,
    Query(params): Query<BotFilterQuery>,
) -> Result<Json<Value>> {
    let items = state.sandbox.list_grants(params.bot.as_deref()).await?;
    Ok(Json(json!({ "items": items })))
}

pub(crate) async fn create_grant(
    State(state): State<AppState>,
    Json(payload): Json<CreateGrantRequest>,
) -> Result<(StatusCode, Json<Value>)> {
    let kind = GrantKind::from_str(&payload.kind)?;
    let grant = state
        .sandbox
        .add_grant(NewGrant {
            bot_id: payload.bot_id,
            kind,
            value: payload.value,
            granted_by: GrantSource::Operator,
            reason: payload.reason,
        })
        .await?;
    Ok((StatusCode::CREATED, Json(json!({ "grant": grant }))))
}

pub(crate) async fn delete_grant(
    State(state): State<AppState>,
    Query(params): Query<DeleteGrantQuery>,
) -> Result<Json<Value>> {
    let bot = params.bot.trim();
    let value = params.value.trim();
    if bot.is_empty() || value.is_empty() {
        return Err(AppError::Validation(
            "bot and value query parameters must not be empty".into(),
        ));
    }
    let kind = GrantKind::from_str(&params.kind)?;
    let removed = state.sandbox.remove_grant(bot, kind, value).await?;
    if !removed {
        return Err(AppError::NotFound(format!(
            "sandbox grant ({bot}, {}, {value}) not found",
            kind.as_str()
        )));
    }
    Ok(Json(json!({ "removed": true })))
}

pub(crate) async fn list_pending(
    State(state): State<AppState>,
    Query(params): Query<BotFilterQuery>,
) -> Result<Json<Value>> {
    let items = state.sandbox.list_pending(params.bot.as_deref()).await?;
    Ok(Json(json!({ "items": items })))
}

pub(crate) async fn resolve_pending(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<ResolvePendingRequest>,
) -> Result<Json<Value>> {
    let decision = PendingDecision::from_str(&payload.decision)?;
    let resolved = state.sandbox.resolve_pending(&id, decision).await?;
    Ok(Json(serde_json::to_value(resolved).unwrap_or_default()))
}
