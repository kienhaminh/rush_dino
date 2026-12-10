use crate::AppState;
use axum::{
    extract::{Path, State},
    Json,
};
use rushdino_common::Result;
use serde_json::Value;

pub use crate::context_admin::policy::{Activation, Grant};

pub async fn activate(
    State(state): State<AppState>,
    Json(req): Json<Activation>,
) -> Result<Json<Value>> {
    Ok(Json(
        crate::context_admin::policy::activate(&state, req).await?,
    ))
}

pub async fn list(State(state): State<AppState>) -> Result<Json<Value>> {
    Ok(Json(crate::context_admin::policy::list(&state).await?))
}

pub async fn revoke(State(state): State<AppState>, Path(id): Path<String>) -> Result<Json<Value>> {
    Ok(Json(
        crate::context_admin::policy::revoke(&state, id).await?,
    ))
}

pub async fn grant(State(state): State<AppState>, Json(req): Json<Grant>) -> Result<Json<Value>> {
    Ok(Json(
        crate::context_admin::policy::grant(&state, req).await?,
    ))
}

pub async fn revoke_grant(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>> {
    Ok(Json(
        crate::context_admin::policy::revoke_grant(&state, id).await?,
    ))
}
