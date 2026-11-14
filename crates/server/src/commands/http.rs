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
use crate::{operator::AuthenticatedOperator, state::AppState};

fn respond(result: CommandResult) -> Response {
    let status =
        StatusCode::from_u16(result.http_status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (status, Json(result)).into_response()
}

/// The authenticated operator, or the agent its caller token stands in for (ADR 0061).
async fn caller(
    state: &AppState,
    principal: &Option<Extension<AuthenticatedOperator>>,
    agent: &crate::routes::RequestCaller,
) -> Result<Caller, CommandError> {
    match principal {
        Some(Extension(actual)) if state.operator.principal().id == actual.id => {}
        _ => return Err(unauthenticated()),
    }
    match agent.caller() {
        Some(agent) => state
            .commands
            .agent_principal(&agent)
            .await
            .map_err(|error| CommandError::invalid(error.to_string())),
        None => Ok(Caller::Operator),
    }
}

fn unauthenticated() -> CommandError {
    CommandError::new(
        ErrorCode::Unauthenticated,
        "sign the request with the configured operator credential",
    )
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
    agent: crate::routes::RequestCaller,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    match caller(&state, &principal, &agent).await {
        Ok(caller) => invoke_get(&state, caller, "catalog.list", query, Map::new()).await,
        Err(error) => rejected(error),
    }
}

/// `GET /api/commands/v1/catalog/:command_id` — `catalog.describe`.
pub async fn describe(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    agent: crate::routes::RequestCaller,
    Path(command_id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let caller = match caller(&state, &principal, &agent).await {
        Ok(caller) => caller,
        Err(error) => return rejected(error),
    };
    let mut arguments = Map::new();
    arguments.insert("commandId".to_owned(), Value::String(command_id));
    invoke_get(&state, caller, "catalog.describe", query, arguments).await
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
    agent: crate::routes::RequestCaller,
    body: Bytes,
) -> Response {
    let caller = match caller(&state, &principal, &agent).await {
        Ok(caller) => caller,
        Err(error) => return rejected(error),
    };
    let request = match body_json(&body) {
        Ok(request) => request,
        Err(error) => return rejected(error),
    };
    respond(state.commands.invoke(&caller, request).await)
}
