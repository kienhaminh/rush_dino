//! `POST /api/agent-tools/:kind`: the tools behind `rushdino session|memory|knowledge search`,
//! `memory ask` and `agent inbox`, run as the agent named by the caller header.
use axum::{extract::Path, extract::State, http::HeaderMap, Json};
use rushdino_agent::caller::{Caller, CALLER_HEADER};
use rushdino_common::Result;
use serde::Deserialize;
use serde_json::Value;

use crate::state::AppState;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentToolRequest {
    /// The tool's own arguments, such as `query` and `limit`.
    pub args: Value,
    pub project_id: Option<String>,
}

pub async fn run(
    Path(kind): Path<String>,
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<AgentToolRequest>,
) -> Result<Json<Value>> {
    let caller = headers
        .get(CALLER_HEADER)
        .and_then(|value| value.to_str().ok())
        .and_then(Caller::decode);
    let output = state
        .engine()?
        .run_agent_tool(&kind, request.args, request.project_id, caller)
        .await?;
    Ok(Json(
        serde_json::from_str(&output).unwrap_or(Value::String(output)),
    ))
}
