use axum::{
    extract::{Query, State},
    Json,
};
use serde::Deserialize;

use rushdino_common::{AppError, Result};

use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct FactsQuery {
    pub q: Option<String>,
    pub limit: Option<usize>,
}

pub async fn facts(
    State(state): State<AppState>,
    Query(query): Query<FactsQuery>,
) -> Result<Json<serde_json::Value>> {
    let service = state.knowledge_graph().ok_or_else(|| {
        AppError::Validation("Knowledge graph is disabled — enable it in Settings".to_owned())
    })?;
    let q = query.q.unwrap_or_default();
    let limit = query.limit.unwrap_or(20).clamp(1, 100);
    let items = service.facts(&q, limit).await?;
    Ok(Json(serde_json::json!({ "items": items })))
}
