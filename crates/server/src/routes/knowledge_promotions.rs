use crate::AppState;
use axum::{
    extract::{Path, State},
    Json,
};
use rushdino_agent::dreaming::promotion::Promotion;
use rushdino_common::Result;
use serde_json::Value;

pub use crate::context_admin::promotions::RejectRequest;

pub async fn list(State(state): State<AppState>) -> Result<Json<Value>> {
    Ok(Json(crate::context_admin::promotions::list(&state).await?))
}

pub async fn reject(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(request): Json<RejectRequest>,
) -> Result<Json<Promotion>> {
    Ok(Json(
        crate::context_admin::promotions::reject(&state, id, request).await?,
    ))
}

pub async fn apply(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Promotion>> {
    Ok(Json(
        crate::context_admin::promotions::apply(&state, id).await?,
    ))
}

pub async fn undo(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(request): Json<RejectRequest>,
) -> Result<Json<Promotion>> {
    Ok(Json(
        crate::context_admin::promotions::undo(&state, id, request).await?,
    ))
}
