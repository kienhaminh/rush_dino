//! `POST /api/search/:kind`: Operator-only search across memory and conversation history
//! (`rushdino memory search` / `rushdino session search`).
use axum::{extract::Path, extract::State, Json};
use rushdino_common::Result;
use serde::Deserialize;
use serde_json::Value;

use crate::state::AppState;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchRequest {
    pub args: Value,
}

pub async fn run(
    Path(kind): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<SearchRequest>,
) -> Result<Json<Value>> {
    let output = state
        .engine()?
        .run_operator_search(&kind, request.args)
        .await?;
    Ok(Json(
        serde_json::from_str(&output).unwrap_or(Value::String(output)),
    ))
}
