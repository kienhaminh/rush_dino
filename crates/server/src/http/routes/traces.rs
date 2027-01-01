//! Execution traces (`GET /api/traces`, `GET /api/traces/:id`) and aggregated usage/cache metrics
//! (`GET /api/metrics`).
use axum::{
    Json,
    extract::{Path, Query, State},
};
use rushdino_agent::trace::{self, TraceDetail, TraceList, TraceMetrics, TraceQuery};
use rushdino_common::{AppError, Result};
use serde::Deserialize;

use crate::state::AppState;

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TracesQuery {
    pub bot_id: Option<String>,
    pub conversation_id: Option<String>,
    pub kind: Option<String>,
    pub status: Option<String>,
    pub from: Option<String>,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MetricsQuery {
    pub bot_id: Option<String>,
    pub conversation_id: Option<String>,
    pub from: Option<String>,
}

pub(crate) async fn list(
    State(state): State<AppState>,
    Query(params): Query<TracesQuery>,
) -> Result<Json<TraceList>> {
    let list = state
        .traces
        .list_traces(&TraceQuery {
            bot_id: params.bot_id,
            conversation_id: params.conversation_id,
            kind: params.kind,
            status: params.status,
            from: params.from,
            limit: params.limit,
            offset: params.offset,
        })
        .await?;
    Ok(Json(list))
}

pub(crate) async fn get(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<TraceDetail>> {
    let detail = state
        .traces
        .get_trace(&id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("trace '{id}' not found")))?;
    Ok(Json(detail))
}

pub(crate) async fn metrics(
    State(state): State<AppState>,
    Query(params): Query<MetricsQuery>,
) -> Result<Json<TraceMetrics>> {
    let data = state
        .traces
        .metrics(&trace::MetricsQuery {
            bot_id: params.bot_id,
            conversation_id: params.conversation_id,
            from: params.from,
        })
        .await?;
    Ok(Json(data))
}
