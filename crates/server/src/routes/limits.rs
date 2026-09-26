//! GET /api/limits/today — today's spend versus each cap, from the enforcing ledger.
use axum::{extract::State, Json};
use serde_json::Value;

use rushdino_common::Result;

use crate::state::AppState;

pub async fn today(State(state): State<AppState>) -> Result<Json<Value>> {
    Ok(Json(state.orchestration.spend.today_summary().await?))
}
