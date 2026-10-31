//! Read-only recall for the operator and the `rushdino session|memory|knowledge search` CLI.
use axum::{extract::Path, extract::State, Json};
use rushdino_common::Result;
use serde::Deserialize;
use serde_json::Value;

use crate::state::AppState;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchRequest {
    /// The recall tool's own arguments, such as `query` and `limit`.
    pub args: Value,
    pub project_id: Option<String>,
}

pub async fn search(
    Path(kind): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<SearchRequest>,
) -> Result<Json<Value>> {
    let output = state
        .engine()?
        .search(&kind, request.args, request.project_id)
        .await?;
    Ok(Json(
        serde_json::from_str(&output).unwrap_or(Value::String(output)),
    ))
}
