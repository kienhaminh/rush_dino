use axum::{
    body::Bytes,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    Extension, Json,
};
use rushdino_common::commands::{CommandError, CommandResult, ErrorCode};
use serde_json::Value;

use crate::{operator::AuthenticatedOperator, state::AppState};

fn respond(result: CommandResult) -> Response {
    let status =
        StatusCode::from_u16(result.http_status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (status, Json(result)).into_response()
}

fn ensure_operator(
    state: &AppState,
    principal: &Option<Extension<AuthenticatedOperator>>,
) -> Result<(), CommandError> {
    match principal {
        Some(Extension(actual)) if state.operator.principal().id == actual.id => Ok(()),
        _ => Err(CommandError::new(
            ErrorCode::Unauthenticated,
            "sign the request with the configured operator credential",
        )),
    }
}

fn body_json(body: &Bytes) -> Result<Value, CommandError> {
    serde_json::from_slice::<Value>(body)
        .map_err(|error| CommandError::invalid(format!("request body is not JSON: {error}")))
}

fn rejected(error: CommandError) -> Response {
    respond(CommandResult::failed(None, None, None, error))
}

/// `POST /api/commands/v1/invoke` — any command by envelope.
pub async fn invoke(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    body: Bytes,
) -> Response {
    if let Err(error) = ensure_operator(&state, &principal) {
        return rejected(error);
    }
    let request = match body_json(&body) {
        Ok(request) => request,
        Err(error) => return rejected(error),
    };
    respond(state.commands.invoke(request).await)
}
