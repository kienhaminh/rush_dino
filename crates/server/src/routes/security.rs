//! The security log (sandbox plan GĐ0): control-plane changes and the hosts bots reached, and a
//! check that no row of the log was changed or removed.
use axum::{
    extract::{Query, State},
    Json,
};
use rushdino_common::{security_log, Result};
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
