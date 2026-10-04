use axum::{extract::State, Extension, Json};
use serde::Serialize;

use rushdino_common::{AppError, Result};

use crate::{orchestration::AuthenticatedOperator, state::AppState};

#[derive(Debug, Serialize)]
pub struct ApprovalsResponse {
    pub inputs: Vec<rushdino_agent::InputRequest>,
    /// Pending command approvals; listed only to the signed operator.
    pub commands: Vec<serde_json::Value>,
}

pub async fn list_approvals(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
) -> Result<Json<ApprovalsResponse>> {
    let signed = matches!(
        (state.orchestration.principal(), &principal),
        (Some(expected), Some(Extension(actual))) if expected.id == actual.id
    );
    let commands = if signed {
        state
            .commands
            .pending_approvals()
            .await
            .map_err(|error| AppError::Agent(error.message))?
    } else {
        Vec::new()
    };

    Ok(Json(ApprovalsResponse {
        inputs: state.input_gate.list_pending().await,
        commands,
    }))
}
