use axum::{extract::State, Json};
use rushdino_agent::epoch::retention::{self, RetentionReport};
use rushdino_common::{AppConfig, Result};

use crate::state::AppState;

async fn report(state: AppState, preview: bool) -> Result<Json<RetentionReport>> {
    let config = AppConfig::load_from_path(&state.config_path)?;
    Ok(Json(
        retention::run(
            state.pool().as_ref(),
            config.prompt.epoch_retention_days,
            chrono::Utc::now(),
            preview,
        )
        .await?,
    ))
}

pub async fn preview(State(state): State<AppState>) -> Result<Json<RetentionReport>> {
    report(state, true).await
}

pub async fn cleanup(State(state): State<AppState>) -> Result<Json<RetentionReport>> {
    report(state, false).await
}
