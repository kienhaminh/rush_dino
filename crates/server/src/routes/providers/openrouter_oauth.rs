use axum::{extract::State, Json};
use rushdino_common::Result;
use serde::Deserialize;

use crate::{
    provider_profiles::openrouter_oauth::{
        complete_openrouter_connect, start_openrouter_connect, OpenRouterConnectCompleteOutcome,
        OpenRouterConnectStartOutcome,
    },
    AppState,
};

#[derive(Debug, Deserialize)]
pub struct ConnectStartRequest {
    callback_url: String,
    state: String,
}

#[derive(Debug, Deserialize)]
pub struct ConnectCompleteRequest {
    session_id: String,
    redirect_url: String,
}

pub async fn connect_start(
    State(state): State<AppState>,
    Json(payload): Json<ConnectStartRequest>,
) -> Result<Json<OpenRouterConnectStartOutcome>> {
    let response = start_openrouter_connect(&state, payload.callback_url, payload.state).await?;
    Ok(Json(response))
}

pub async fn connect_complete(
    State(state): State<AppState>,
    Json(payload): Json<ConnectCompleteRequest>,
) -> Result<Json<OpenRouterConnectCompleteOutcome>> {
    let response =
        complete_openrouter_connect(&state, payload.session_id, payload.redirect_url).await?;
    Ok(Json(response))
}
