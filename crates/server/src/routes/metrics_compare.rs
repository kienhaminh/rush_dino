//! Cohort comparison of token usage: `GET /api/metrics/compare`.
use std::collections::HashMap;

use axum::{
    extract::{Query, State},
    Json,
};
use rushdino_common::Result;

use crate::{
    metrics_service::compare::{self, CompareResponse},
    state::AppState,
};

pub async fn compare(
    State(state): State<AppState>,
    Query(params): Query<HashMap<String, String>>,
) -> Result<Json<CompareResponse>> {
    Ok(Json(compare::compare_metrics(&state, params).await?))
}
