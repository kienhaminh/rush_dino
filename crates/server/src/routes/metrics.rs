use axum::{
    extract::{Query, State},
    Json,
};
use rushdino_common::Result;

use crate::{
    metrics_service::{self, MetricsQuery, MetricsResponse},
    state::AppState,
};

pub async fn get_metrics(
    State(state): State<AppState>,
    Query(query): Query<MetricsQuery>,
) -> Result<Json<MetricsResponse>> {
    Ok(Json(metrics_service::collect_metrics(&state, query).await?))
}
