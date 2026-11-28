use axum::{extract::State, Json};

use rushdino_common::Result;

use crate::{
    attention_service::{self, AttentionResponse},
    state::AppState,
};

/// `GET /api/attention` — unified inbox of approvals, paused bots, active blockers/reviews,
/// failed recurring routines, and spend-budget alerts.
pub async fn get_attention(State(state): State<AppState>) -> Result<Json<AttentionResponse>> {
    Ok(Json(attention_service::collect_attention(&state).await?))
}
