use axum::{extract::State, Extension, Json};
use serde::Deserialize;
use serde_json::Value;

use crate::{
    orchestration::{AuthenticatedOperator, PilotApiError},
    state::AppState,
};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KillSwitchRequest {
    pub engaged: bool,
}

pub async fn get_kill_switch(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
) -> Result<Json<Value>, PilotApiError> {
    state.orchestration.owner(principal)?;
    let current = state.orchestration.safety.kill_switch.state().await?;
    Ok(Json(serde_json::to_value(current).unwrap_or_default()))
}

pub async fn set_kill_switch(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Json(request): Json<KillSwitchRequest>,
) -> Result<Json<Value>, PilotApiError> {
    state.orchestration.owner(principal)?;
    Ok(Json(
        state
            .orchestration
            .set_kill_switch(request.engaged, "operator:api")
            .await?,
    ))
}
