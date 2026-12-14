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
    pub agent_id: Option<String>,
    pub service_identity_id: Option<String>,
    pub service_key: Option<String>,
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
    pub bot_services: Vec<rushdino_common::bot_service_identity::BotServiceIdentity>,
    pub root: Option<TreeNode>,
    pub spans: Vec<rushdino_agent::tracing::SpanDto>,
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
            agent_id: crate::agent_workspace_service::optional_bot_filter(
                &state,
                params.agent_id.as_deref(),
            )
            .await?,
            service_identity_id: params.service_identity_id,
            service_key: params.service_key,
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
    let bot_services =
        rushdino_agent::tracing::query::get_bot_services(state.pool().as_ref(), &trace_id).await?;
    let root = build_tree(spans.clone());
    Ok(Json(TraceDetailResponse {
        trace_id,
        bot_services,
        root,
        spans,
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
