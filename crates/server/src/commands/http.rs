use std::collections::HashMap;

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Extension, Json,
};
use rushdino_common::commands::{CommandError, CommandResult, ErrorCode, PROTOCOL_VERSION};
use serde_json::{json, Map, Value};

use super::Caller;
use crate::{orchestration::AuthenticatedOperator, state::AppState};

fn respond(result: CommandResult) -> Response {
    let status =
        StatusCode::from_u16(result.http_status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (status, Json(result)).into_response()
}

/// Command routes require the signed operator even when HMAC is disabled
/// for the legacy API.
fn operator(
    state: &AppState,
    principal: Option<Extension<AuthenticatedOperator>>,
) -> Option<Caller> {
    match (state.orchestration.principal(), principal) {
        (Some(expected), Some(Extension(actual))) if expected.id == actual.id => {
            Some(Caller::Operator)
        }
        _ => None,
    }
}

fn unauthenticated() -> Response {
    respond(CommandResult::failed(
        None,
        None,
        None,
        CommandError::new(
            ErrorCode::Unauthenticated,
            "sign the request with the configured operator credential",
        ),
    ))
}

fn query_value(key: &str, raw: String) -> Value {
    let typed = match key {
        "limit" | "contractVersion" => raw.parse::<i64>().ok().map(Value::from),
        "availableOnly" => raw.parse::<bool>().ok().map(Value::from),
        _ => None,
    };
    typed.unwrap_or(Value::String(raw))
}

async fn invoke_get(
    state: &AppState,
    caller: Caller,
    command_id: &str,
    mut query: HashMap<String, String>,
    mut arguments: Map<String, Value>,
) -> Response {
    let request_id = query
        .remove("requestId")
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    for (key, raw) in query {
        let value = query_value(&key, raw);
        arguments.insert(key, value);
    }
    let request = json!({
        "protocolVersion": PROTOCOL_VERSION,
        "commandId": command_id,
        "contractVersion": 1,
        "requestId": request_id,
        "arguments": arguments,
    });
    respond(state.commands.invoke(&caller, request).await)
}

/// `GET /api/commands/v1/catalog` — `catalog.list`.
pub async fn list(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    match operator(&state, principal) {
        Some(caller) => invoke_get(&state, caller, "catalog.list", query, Map::new()).await,
        None => unauthenticated(),
    }
}

/// `GET /api/commands/v1/catalog/:command_id` — `catalog.describe`.
pub async fn describe(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path(command_id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let Some(caller) = operator(&state, principal) else {
        return unauthenticated();
    };
    let mut arguments = Map::new();
    arguments.insert("commandId".to_owned(), Value::String(command_id));
    invoke_get(&state, caller, "catalog.describe", query, arguments).await
}

/// `POST /api/commands/v1/invoke` — any command by envelope.
pub async fn invoke(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    body: Bytes,
) -> Response {
    let Some(caller) = operator(&state, principal) else {
        return unauthenticated();
    };
    match serde_json::from_slice::<Value>(&body) {
        Ok(request) => respond(state.commands.invoke(&caller, request).await),
        Err(error) => respond(CommandResult::failed(
            None,
            None,
            None,
            CommandError::invalid(format!("request body is not JSON: {error}")),
        )),
    }
}
