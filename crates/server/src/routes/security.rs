//! The security log (sandbox plan GĐ0): control-plane changes and the hosts bots reached, and a
//! check that no row of the log was changed or removed. The folders and hosts the sandbox let
//! each bot reach (GĐ2), and the checkpoints taken before bots' runs with their undo (GĐ3).
use axum::{
    extract::{Path, Query, State},
    Json,
};
use rushdino_common::{
    run_checkpoints,
    sandbox_grants::{self, GrantKind},
    security_log, AppError, Result,
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::state::AppState;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogQuery {
    /// Only events of this kind (`config_changed`, `egress_new_host`, …).
    pub kind: Option<String>,
    /// Only events older than this sequence number, to page back.
    pub before: Option<i64>,
    pub limit: Option<u32>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EgressQuery {
    pub bot: Option<String>,
    /// `known`, `new`, `private` or `denylisted`.
    pub verdict: Option<String>,
    pub limit: Option<u32>,
}

pub async fn log(
    State(state): State<AppState>,
    Query(query): Query<LogQuery>,
) -> Result<Json<Value>> {
    let events = security_log::list(
        state.runtime.pool().as_ref(),
        query.kind.as_deref(),
        query.before,
        query.limit.unwrap_or(100),
    )
    .await?;
    let next_before = events.last().map(|event| event.seq);
    Ok(Json(json!({ "items": events, "nextBefore": next_before })))
}

pub async fn egress(
    State(state): State<AppState>,
    Query(query): Query<EgressQuery>,
) -> Result<Json<Value>> {
    let hosts = crate::egress::list(
        state.runtime.pool().as_ref(),
        query.bot.as_deref(),
        query.verdict.as_deref(),
        query.limit.unwrap_or(200),
    )
    .await?;
    Ok(Json(json!({ "items": hosts })))
}

pub async fn verify(State(state): State<AppState>) -> Result<Json<Value>> {
    let verification = security_log::verify(state.runtime.pool().as_ref()).await?;
    Ok(Json(json!({
        "rows": verification.rows,
        "intact": verification.broken_at.is_none(),
        "brokenAt": verification.broken_at,
    })))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotQuery {
    pub bot: Option<String>,
    pub limit: Option<u32>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GrantQuery {
    pub bot: String,
    /// `path`, `host` or `connector`.
    pub kind: String,
    pub value: String,
}

/// The folders and hosts the sandbox lets bots reach beyond their turn's own, and the connector
/// actions bots run without the operator being asked again.
pub async fn grants(
    State(state): State<AppState>,
    Query(query): Query<BotQuery>,
) -> Result<Json<Value>> {
    let grants = sandbox_grants::list(state.runtime.pool().as_ref(), query.bot.as_deref()).await?;
    Ok(Json(json!({ "items": grants })))
}

/// Removes a grant; the bot's next command no longer has it.
pub async fn revoke_grant(
    State(state): State<AppState>,
    Query(query): Query<GrantQuery>,
) -> Result<Json<Value>> {
    let kind = GrantKind::parse(&query.kind)
        .ok_or_else(|| AppError::Validation("kind must be `path`, `host` or `connector`".into()))?;
    let removed = sandbox_grants::revoke(
        state.runtime.pool().as_ref(),
        &query.bot,
        kind,
        &query.value,
    )
    .await?;
    if !removed {
        return Err(AppError::NotFound(format!(
            "{} has no {} grant {}",
            query.bot, query.kind, query.value
        )));
    }
    Ok(Json(json!({ "removed": true })))
}

/// Snapshots taken before bots' runs changed a repository, newest first.
pub async fn checkpoints(
    State(state): State<AppState>,
    Query(query): Query<BotQuery>,
) -> Result<Json<Value>> {
    let items = run_checkpoints::list(
        state.runtime.pool().as_ref(),
        query.bot.as_deref(),
        query.limit.unwrap_or(50),
    )
    .await?;
    Ok(Json(json!({ "items": items })))
}

/// Puts a repository's files back as they were when the checkpoint was taken.
pub async fn restore_checkpoint(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>> {
    let restored = rushdino_agent::checkpoint::restore(state.runtime.pool().as_ref(), &id).await?;
    Ok(Json(serde_json::to_value(restored).map_err(|error| {
        AppError::Agent(format!("restore result: {error}"))
    })?))
}
