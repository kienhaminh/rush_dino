//! OpenRouter browser PKCE API-key issuance endpoints (`POST /api/openrouter/auth`, `POST /api/openrouter/auth/:id`).
use axum::{
    Json,
    extract::{Path, State},
};
use rushdino_common::{AppError, Result};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub(crate) struct StartOpenRouterRequest {
    #[serde(alias = "callbackUrl")]
    pub callback_url: String,
    #[serde(default)]
    pub state: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct CompleteOpenRouterRequest {
    #[serde(alias = "redirectUrl")]
    pub redirect_url: String,
}

pub(crate) async fn start(
    State(state): State<AppState>,
    Json(payload): Json<StartOpenRouterRequest>,
) -> Result<Json<Value>> {
    let result = state.openrouter.start(
        &state.providers,
        &payload.callback_url,
        payload.state.as_deref(),
    )?;
    Ok(Json(serde_json::to_value(result).unwrap_or(Value::Null)))
}

pub(crate) async fn complete(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<CompleteOpenRouterRequest>,
) -> Result<Json<Value>> {
    let redirect = payload.redirect_url.trim();
    if redirect.is_empty() {
        return Err(AppError::Validation(
            "redirect_url must not be empty".into(),
        ));
    }
    let profile_id = state
        .openrouter
        .complete(&state.providers, &id, redirect)
        .await?;
    Ok(Json(json!({
        "status": "connected",
        "profile_id": profile_id,
    })))
}
