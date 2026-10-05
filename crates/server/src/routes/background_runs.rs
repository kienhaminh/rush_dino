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
    pub project_id: Option<String>,
    pub kind: Option<String>,
}

pub async fn create_background_run(
    State(state): State<AppState>,
    Json(payload): Json<BackgroundActionRequest>,
) -> Result<Json<RunSnapshot>> {
    Ok(Json(
        state
            .background_engine()?
            .start_background_action(
                &payload.message,
                payload.title.as_deref(),
                payload.project_id.as_deref(),
                payload.kind.as_deref(),
            )
            .await?,
    ))
}

pub async fn list_background_runs(
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>> {
    let items = state.engine()?.list_background_actions(100).await?;
    Ok(Json(serde_json::json!({"items": items})))
}
