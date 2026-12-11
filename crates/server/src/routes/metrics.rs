use std::collections::HashMap;

use axum::{
    extract::{Query, State},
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
