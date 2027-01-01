//! Unified OAuth PKCE sign-in HTTP routes (`POST /api/oauth`, `GET /api/oauth/:id`, `POST /api/oauth/:id`).
use axum::{
    Json,
    extract::{Path, State},
};
use rushdino_common::{AppError, Result};
use serde::Deserialize;
use serde_json::Value;

use crate::{runtime::oauth::StartRequest, state::AppState};

#[derive(Debug, Deserialize)]
pub(crate) struct CompleteOAuthRequest {
    #[serde(alias = "redirectUrl")]
    pub redirect_url: String,
}

pub(crate) async fn start(
    State(state): State<AppState>,
    Json(payload): Json<StartRequest>,
) -> Result<Json<Value>> {
    let result = state.oauth.start(state.providers.clone(), payload).await?;
    Ok(Json(serde_json::to_value(result).unwrap_or(Value::Null)))
}

pub(crate) async fn status(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    let result = state.oauth.status(&id)?;
    Ok(Json(serde_json::to_value(result).unwrap_or(Value::Null)))
}

pub(crate) async fn complete(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<CompleteOAuthRequest>,
) -> Result<Json<Value>> {
    let redirect = payload.redirect_url.trim();
    if redirect.is_empty() {
        return Err(AppError::Validation(
            "redirect_url must not be empty".into(),
        ));
    }
    let result = state
        .oauth
        .complete(&state.providers, &id, redirect)
        .await?;
    Ok(Json(serde_json::to_value(result).unwrap_or(Value::Null)))
}
