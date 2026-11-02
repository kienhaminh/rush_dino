use axum::{
    extract::{Path, Query, State},
    Json,
};
use serde::{Deserialize, Serialize};

use rushdino_agent::tracing::{build_tree, get_spans, list_roots, TraceListFilter, TreeNode};
use rushdino_common::{AppError, Result};

use crate::state::AppState;

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TraceListParams {
    pub status: Option<String>,
    pub conversation_id: Option<String>,
    pub workflow_id: Option<String>,
    pub agent_id: Option<String>,
    pub cron_job_id: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceListResponse {
    pub items: Vec<rushdino_agent::tracing::TraceRootDto>,
    pub total: i64,
    pub limit: i64,
    pub offset: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceDetailResponse {
    pub trace_id: String,
    pub root: Option<TreeNode>,
    pub spans: Vec<rushdino_agent::tracing::SpanDto>,
    pub linked_traces: Vec<rushdino_agent::tracing::query::LinkedTraceDto>,
}

pub async fn list_traces(
    State(state): State<AppState>,
    Query(params): Query<TraceListParams>,
) -> Result<Json<TraceListResponse>> {
    let limit = params.limit.unwrap_or(50).clamp(1, 200);
    let offset = params.offset.unwrap_or(0).max(0);
    let (items, total) = list_roots(
        state.pool().as_ref(),
        &TraceListFilter {
            status: params.status,
            conversation_id: params.conversation_id,
            workflow_id: params.workflow_id,
            agent_id: params.agent_id,
            cron_job_id: params.cron_job_id,
            from: params.from,
            to: params.to,
            limit,
            offset,
        },
    )
    .await?;
    Ok(Json(TraceListResponse {
        items,
        total,
        limit,
        offset,
    }))
}

pub async fn get_trace(
    State(state): State<AppState>,
    Path(trace_id): Path<String>,
) -> Result<Json<TraceDetailResponse>> {
    let spans = get_spans(state.pool().as_ref(), &trace_id).await?;
    if spans.is_empty() {
        return Err(AppError::NotFound(format!("trace {trace_id} not found")));
    }
    let linked_traces =
        rushdino_agent::tracing::query::linked_traces(state.pool().as_ref(), &trace_id).await?;
    let root = build_tree(spans.clone());
    Ok(Json(TraceDetailResponse {
        trace_id,
        root,
        spans,
        linked_traces,
    }))
}

pub async fn get_context(
    State(state): State<AppState>,
    Path((trace_id, span_id)): Path<(String, String)>,
) -> Result<Json<Option<rushdino_agent::tracing::request_context::RequestContext>>> {
    Ok(Json(
        rushdino_agent::tracing::request_context::get_request_context(
            state.pool().as_ref(),
            &trace_id,
            &span_id,
        )
        .await?,
    ))
}
