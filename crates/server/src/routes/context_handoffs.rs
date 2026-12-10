use crate::AppState;
use axum::{
    extract::{Path, Query, State},
    Json,
};
use rushdino_common::Result;
use serde_json::Value;

pub use crate::context_admin::handoffs::{HandoffRequest, ListHandoffsQuery};

pub async fn write(
    State(state): State<AppState>,
    Json(request): Json<HandoffRequest>,
) -> Result<Json<Value>> {
    Ok(Json(
        crate::context_admin::handoffs::write(&state, request).await?,
    ))
}

pub async fn history(State(state): State<AppState>, Path(id): Path<String>) -> Result<Json<Value>> {
    Ok(Json(
        crate::context_admin::handoffs::history(&state, id).await?,
    ))
}

pub async fn list(
    State(state): State<AppState>,
    Query(query): Query<ListHandoffsQuery>,
) -> Result<Json<Value>> {
    Ok(Json(
        crate::context_admin::handoffs::list(&state, query).await?,
    ))
}
