//! Operator routes for live background runtime status and deferred digest flushing.
//! Runtime limits and notification policy reuse `GET/PATCH /api/config`.

use axum::{extract::State, Json};
use chrono::Utc;
use serde::Serialize;

use rushdino_agent::{
    conversation::ConversationManager,
    safety::{background_status, flush_due_deferred, BackgroundStatus},
};
use rushdino_common::Result;

use crate::state::AppState;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FlushDeferredResponse {
    pub flushed: usize,
}

pub async fn get_status(State(state): State<AppState>) -> Result<Json<BackgroundStatus>> {
    let status = background_status(state.pool().as_ref(), state.runtime.safety().as_ref()).await?;
    Ok(Json(status))
}

pub async fn flush_deferred(State(state): State<AppState>) -> Result<Json<FlushDeferredResponse>> {
    let conversations = ConversationManager::new(state.pool())
        .with_commit_notifier(state.runtime.agent_runtime().commit_notifier());
    let flushed =
        flush_due_deferred(state.pool().as_ref(), &conversations, Utc::now(), true).await?;
    Ok(Json(FlushDeferredResponse { flushed }))
}
