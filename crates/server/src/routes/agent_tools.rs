//! `POST /api/agent-tools/:kind`: the tools behind `rushdino session|memory|knowledge search`
//! and `agent message|inbox`, run as the agent named by the caller token.
use axum::{extract::Path, extract::State, Json};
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
    agent: crate::routes::RequestCaller,
    Json(request): Json<AgentToolRequest>,
) -> Result<Json<Value>> {
    let caller = agent.caller();
    let output = state
        .engine()?
        .run_agent_tool(&kind, request.args, request.project_id, caller)
        .await?;
    Ok(Json(
        serde_json::from_str(&output).unwrap_or(Value::String(output)),
    ))
}
