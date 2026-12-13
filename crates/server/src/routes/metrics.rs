use std::collections::HashMap;

use axum::{
    extract::{Path, Query, State},
    Json,
};
use rushdino_agent::tracing::bottlenecks::{self, Bottlenecks};
use rushdino_common::Result;

use crate::{
    metrics_service::{
        self,
        compare::{self, filter_of, CompareResponse},
        prompt_cache::{self, PromptCacheQuery, PromptCacheReport},
        MetricsQuery, MetricsResponse,
    },
    provider_runtime::subscriptions::{self, SubscriptionMetrics},
    state::AppState,
};

pub async fn get_metrics(
    State(state): State<AppState>,
    Query(query): Query<MetricsQuery>,
) -> Result<Json<MetricsResponse>> {
    Ok(Json(metrics_service::collect_metrics(&state, query).await?))
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TaskQuery {
    agent_id: String,
    range: String,
    #[serde(default)]
    tz_offset_minutes: i32,
}

pub(crate) async fn recent_tasks(
    State(state): State<AppState>,
    Query(query): Query<TaskQuery>,
) -> Result<Json<Vec<metrics_service::work_log::BotTask>>> {
    Ok(Json(
        metrics_service::recent_tasks(
            &state,
            &crate::agent_workspace_service::bot_filter(&state, &query.agent_id).await?,
            &query.range,
            query.tz_offset_minutes,
        )
        .await?,
    ))
}

pub async fn get_prompt_cache(
    State(state): State<AppState>,
    Query(query): Query<PromptCacheQuery>,
) -> Result<Json<PromptCacheReport>> {
    Ok(Json(
        prompt_cache::collect_prompt_cache(&state, query).await?,
    ))
}

pub async fn compare(
    State(state): State<AppState>,
    Query(params): Query<HashMap<String, String>>,
) -> Result<Json<CompareResponse>> {
    Ok(Json(compare::compare_metrics(&state, params).await?))
}

pub async fn bottlenecks(
    State(state): State<AppState>,
    Query(params): Query<HashMap<String, String>>,
) -> Result<Json<Bottlenecks>> {
    let filter = filter_of(&params, "")?;
    Ok(Json(
        bottlenecks::rank(state.pool().as_ref(), &filter).await?,
    ))
}

pub async fn get_usage(State(state): State<AppState>) -> Result<Json<Vec<SubscriptionMetrics>>> {
    Ok(Json(subscriptions::read_cached(&state.runtime).await?))
}

pub async fn get_dreaming(
    State(state): State<AppState>,
    Query(query): Query<MetricsQuery>,
) -> Result<Json<metrics_service::dreaming::Response>> {
    Ok(Json(
        metrics_service::dreaming::collect(&state, query).await?,
    ))
}

pub async fn dreaming_proposals(
    State(state): State<AppState>,
    Query(query): Query<metrics_service::dreaming::proposals::PageQuery>,
) -> Result<Json<metrics_service::dreaming::proposals::Page>> {
    Ok(Json(
        metrics_service::dreaming::proposals::page(&state, query).await?,
    ))
}

pub async fn dreaming_proposal(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<metrics_service::dreaming::proposals::Detail>> {
    Ok(Json(
        metrics_service::dreaming::proposals::detail(&state, &id).await?,
    ))
}
