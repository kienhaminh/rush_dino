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
    #[serde(default)]
    pub source: Source,
}

/// Operator surface that made the change, recorded as `operator:<source>`.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    #[default]
    Api,
    Desktop,
    Cli,
}

impl Source {
    fn actor(&self) -> &'static str {
        match self {
            Self::Api => "operator:api",
            Self::Desktop => "operator:desktop",
            Self::Cli => "operator:cli",
        }
    }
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
            .set_kill_switch(request.engaged, request.source.actor())
            .await?,
    ))
}
