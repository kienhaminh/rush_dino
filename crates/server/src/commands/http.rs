use std::collections::HashMap;

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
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

/// Carries a task credential; accepted only on command routes.
pub const TASK_TOKEN_HEADER: &str = "x-rushdino-task-token";

/// The signed operator. Command routes require it even when HMAC is
/// disabled for the legacy API.
fn operator(
    state: &AppState,
    principal: &Option<Extension<AuthenticatedOperator>>,
) -> Option<String> {
    match (state.orchestration.principal(), principal) {
        (Some(expected), Some(Extension(actual))) if expected.id == actual.id => {
            Some(format!("operator:{}", actual.id))
        }
        _ => None,
    }
}

/// A task credential, or the operator narrowed to the agent its caller token names (ADR 0061); a
/// failing task credential never falls back to operator authority.
async fn caller(
    state: &AppState,
    principal: &Option<Extension<AuthenticatedOperator>>,
    headers: &HeaderMap,
    agent: &crate::routes::RequestCaller,
) -> Result<Caller, Response> {
    if let Some(token) = headers.get(TASK_TOKEN_HEADER) {
        let token = token.to_str().unwrap_or_default();
        return match state.commands.tasks().by_token(token).await {
            Ok(binding) => Ok(Caller::Task(binding)),
            Err(error) => Err(rejected(error)),
        };
    }
    if operator(state, principal).is_none() {
        return Err(unauthenticated());
    }
    match agent.caller() {
        Some(agent) => state
            .commands
            .agent_principal(&agent)
            .await
            .map_err(|error| rejected(CommandError::invalid(error.to_string()))),
        None => Ok(Caller::Operator),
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
    headers: HeaderMap,
    agent: crate::routes::RequestCaller,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    match caller(&state, &principal, &headers, &agent).await {
        Ok(caller) => invoke_get(&state, caller, "catalog.list", query, Map::new()).await,
        Err(response) => response,
    }
}

/// `GET /api/commands/v1/catalog/:command_id` — `catalog.describe`.
pub async fn describe(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    headers: HeaderMap,
    agent: crate::routes::RequestCaller,
    Path(command_id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let caller = match caller(&state, &principal, &headers, &agent).await {
        Ok(caller) => caller,
        Err(response) => return response,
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

/// `POST /api/commands/v1/invoke` — any command by envelope. An operator
/// `exec.task` without a task ID is initial admission.
pub async fn invoke(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    headers: HeaderMap,
    agent: crate::routes::RequestCaller,
    body: Bytes,
) -> Response {
    let caller = match caller(&state, &principal, &headers, &agent).await {
        Ok(caller) => caller,
        Err(response) => return response,
    };
    let request = match body_json(&body) {
        Ok(request) => request,
        Err(error) => return rejected(error),
    };
    if matches!(caller, Caller::Operator)
        && request["commandId"] == "exec.task"
        && request.get("taskId").is_none_or(Value::is_null)
    {
        return admit(&state, &principal, request).await;
    }
    respond(state.commands.invoke(&caller, request).await)
}

/// `POST /api/commands/v1/tasks` — initial task admission by the signed
/// operator; task credentials are refused.
pub async fn tasks(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    headers: HeaderMap,
    agent: crate::routes::RequestCaller,
    body: Bytes,
) -> Response {
    match caller(&state, &principal, &headers, &agent).await {
        Ok(Caller::Operator) => {}
        Ok(_) => {
            return respond(CommandResult::failed(
                Some("exec.task".to_owned()),
                Some(1),
                None,
                CommandError::new(
                    ErrorCode::CapabilityDenied,
                    "task credentials cannot admit tasks",
                ),
            ));
        }
        Err(response) => return response,
    }
    match body_json(&body) {
        Ok(request) => admit(&state, &principal, request).await,
        Err(error) => rejected(error),
    }
}

async fn admit(
    state: &AppState,
    principal: &Option<Extension<AuthenticatedOperator>>,
    request: Value,
) -> Response {
    let Some(principal) = operator(state, principal) else {
        return unauthenticated();
    };
    let engine = match state.engine() {
        Ok(engine) => engine,
        Err(error) => {
            return respond(CommandResult::failed(
                Some("exec.task".to_owned()),
                Some(1),
                None,
                CommandError::new(ErrorCode::ExecutionFailed, error.to_string()),
            ));
        }
    };
    respond(
        state
            .commands
            .admit_task(&engine, &principal, request)
            .await,
    )
}

/// `GET /api/commands/v1/receipts/:request_id` — response-loss recovery.
/// A task reads its own invocation receipts; the operator reads a named
/// task's, or without `taskId` only its own initial admissions.
pub async fn receipt(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    headers: HeaderMap,
    agent: crate::routes::RequestCaller,
    Path(request_id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let caller = match caller(&state, &principal, &headers, &agent).await {
        Ok(caller) => caller,
        Err(response) => return response,
    };
    let task_id = query.get("taskId").map(String::as_str);
    let outcome = state
        .commands
        .receipt(
            &caller,
            operator(&state, &principal).as_deref(),
            &request_id,
            task_id,
        )
        .await;
    match outcome {
        Ok(result) => respond(result),
        Err(error) => respond(CommandResult::failed(None, None, Some(request_id), error)),
    }
}

/// Operator-only inspection; a task credential never reads an event feed,
/// not even its own.
async fn inspector(
    state: &AppState,
    principal: &Option<Extension<AuthenticatedOperator>>,
    headers: &HeaderMap,
    agent: &crate::routes::RequestCaller,
) -> Result<(), Response> {
    match caller(state, principal, headers, agent).await? {
        Caller::Operator => Ok(()),
        _ => Err(rejected(CommandError::new(
            ErrorCode::CapabilityDenied,
            "only the operator inspects task executions",
        ))),
    }
}

fn inspected(outcome: Result<Value, CommandError>) -> Response {
    match outcome {
        Ok(view) => Json(view).into_response(),
        Err(error) => rejected(error),
    }
}

fn number(query: &HashMap<String, String>, key: &str) -> Result<Option<u64>, CommandError> {
    query
        .get(key)
        .map(|raw| {
            raw.parse::<u64>()
                .map_err(|_| CommandError::invalid(format!("{key} must be a non-negative integer")))
        })
        .transpose()
}

/// `GET /api/commands/v1/tasks/:task_id/events` — events after `cursor`.
pub async fn task_events(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    headers: HeaderMap,
    agent: crate::routes::RequestCaller,
    Path(task_id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    if let Err(response) = inspector(&state, &principal, &headers, &agent).await {
        return response;
    }
    let outcome = async {
        let cursor = number(&query, "cursor")?.unwrap_or(0);
        let limit = number(&query, "limit")?;
        state
            .commands
            .task_events(
                &task_id,
                i64::try_from(cursor).unwrap_or(i64::MAX),
                limit.map(|l| i64::try_from(l).unwrap_or(i64::MAX)),
            )
            .await
    }
    .await;
    inspected(outcome)
}

/// `GET /api/commands/v1/tasks/:task_id/executions/:execution_id`.
pub async fn task_execution(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    headers: HeaderMap,
    agent: crate::routes::RequestCaller,
    Path((task_id, execution_id)): Path<(String, String)>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    if let Err(response) = inspector(&state, &principal, &headers, &agent).await {
        return response;
    }
    let outcome = async {
        let offsets = (
            number(&query, "stdoutOffset")?.unwrap_or(0),
            number(&query, "stderrOffset")?.unwrap_or(0),
        );
        state
            .commands
            .inspect_execution(
                &task_id,
                &execution_id,
                offsets,
                number(&query, "maxBytes")?,
            )
            .await
    }
    .await;
    inspected(outcome)
}

/// `GET /api/commands/v1/tasks/:task_id/artifacts/:artifact_id`.
pub async fn task_artifact(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    headers: HeaderMap,
    agent: crate::routes::RequestCaller,
    Path((task_id, artifact_id)): Path<(String, String)>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    if let Err(response) = inspector(&state, &principal, &headers, &agent).await {
        return response;
    }
    let outcome = async {
        state
            .commands
            .inspect_artifact(
                &task_id,
                &artifact_id,
                number(&query, "offsetBytes")?,
                number(&query, "maxBytes")?,
            )
            .await
    }
    .await;
    inspected(outcome)
}
