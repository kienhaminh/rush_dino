use axum::{extract::State, Json};
use serde::Deserialize;

use rushdino_agent::RunSnapshot;
use rushdino_common::Result;

use crate::state::AppState;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BackgroundActionRequest {
    pub message: String,
    pub title: Option<String>,
    pub kind: Option<String>,
}

pub async fn create_background_run(
    State(state): State<AppState>,
    Json(payload): Json<BackgroundActionRequest>,
) -> Result<Json<RunSnapshot>> {
    Ok(Json(
        state
            .engine()?
            .start_background_action(
                &payload.message,
                payload.title.as_deref(),
                payload.kind.as_deref(),
            )
            .await?,
    ))
}

pub async fn list_background_runs(
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>> {
    let items = match state.engine_opt() {
        Some(engine) => engine.list_background_actions(100).await?,
        None => {
            rushdino_agent::list_background_actions_in(
                state.pool().as_ref(),
                state.runtime.agent_runtime().as_ref(),
                100,
            )
            .await?
        }
    };
    Ok(Json(serde_json::json!({"items": items})))
}
