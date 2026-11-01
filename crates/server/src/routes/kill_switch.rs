use axum::{extract::State, Extension, Json};
use serde::Deserialize;
use serde_json::{json, Value};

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
    Ok(Json(json!(
        state.orchestration.safety.kill_switch.state().await?
    )))
}

pub async fn set_kill_switch(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    agent: crate::routes::RequestCaller,
    Json(request): Json<KillSwitchRequest>,
) -> Result<Json<Value>, PilotApiError> {
    state.orchestration.owner(principal)?;
    let change = state
        .orchestration
        .set_kill_switch(
            request.engaged,
            request.source.actor(),
            agent.caller().as_ref(),
        )
        .await?;
    Ok(Json(json!(change)))
}
