//! Operator-only routes for per-bot Telegram connections.

use axum::{extract::Path, extract::State, Json};
use serde::Deserialize;

use rushdino_common::Result;

use crate::{state::AppState, telegram::BotTelegramStatus};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectTelegramRequest {
    pub bot_token: Option<String>,
}

/// GET /api/bots/:id/telegram — read one bot's Telegram connection status.
pub async fn get_connection(
    Path(agent_id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<BotTelegramStatus>> {
    let agent_id = rushdino_common::bot_identity::resolve(state.pool().as_ref(), &agent_id).await?;
    let status = state.telegram.get_connection(&state, &agent_id).await?;
    Ok(Json(status))
}

/// PUT /api/bots/:id/telegram — validate and store a BotFather token and start pairing/polling.
pub async fn connect(
    Path(agent_id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<ConnectTelegramRequest>,
) -> Result<Json<BotTelegramStatus>> {
    state.telegram.require_enabled()?;
    let agent_id = rushdino_common::bot_identity::resolve(state.pool().as_ref(), &agent_id).await?;
    let status = state
        .telegram
        .connect(&state, &agent_id, payload.bot_token)
        .await?;
    Ok(Json(status))
}

/// POST /api/bots/:id/telegram/pair — issue a fresh one-time pairing code and unbind any prior chat.
pub async fn regenerate_pairing(
    Path(agent_id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<BotTelegramStatus>> {
    state.telegram.require_enabled()?;
    let agent_id = rushdino_common::bot_identity::resolve(state.pool().as_ref(), &agent_id).await?;
    let status = state.telegram.regenerate_pairing(&state, &agent_id).await?;
    Ok(Json(status))
}

/// DELETE /api/bots/:id/telegram — disconnect, stop polling, and remove the stored bot token.
pub async fn disconnect(
    Path(agent_id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<BotTelegramStatus>> {
    let agent_id = rushdino_common::bot_identity::resolve(state.pool().as_ref(), &agent_id).await?;
    let status = state.telegram.disconnect(&state, &agent_id).await?;
    Ok(Json(status))
}
