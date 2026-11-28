//! Token bottleneck rankings: `GET /api/metrics/bottlenecks`, filtered like one
//! cohort of `/api/metrics/compare`.
use std::collections::HashMap;

use axum::{
    extract::{Query, State},
    Json,
};
use rushdino_agent::tracing::bottlenecks::{self, Bottlenecks};
use rushdino_common::Result;

use crate::{metrics_service::compare::filter_of, state::AppState};

pub async fn bottlenecks(
    State(state): State<AppState>,
    Query(params): Query<HashMap<String, String>>,
) -> Result<Json<Bottlenecks>> {
    let filter = filter_of(&params, "")?;
    Ok(Json(
        bottlenecks::rank(state.pool().as_ref(), &filter).await?,
    ))
}
