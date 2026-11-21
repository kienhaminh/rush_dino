//! GET /api/spaces lists the binary's Spaces; POST /api/spaces/:id/uninstall removes one.

use axum::{
    extract::{Path, State},
    Json,
};
use rushdino_common::{AppError, Result};
use serde_json::{json, Value};

use crate::{spaces::SpaceView, state::AppState};

pub async fn list_spaces(State(state): State<AppState>) -> Result<Json<Vec<SpaceView>>> {
    match state.runtime.spaces() {
        Some(spaces) => Ok(Json(spaces.status().await?)),
        None => Ok(Json(Vec::new())),
    }
}

pub async fn uninstall_space(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    let spaces = state
        .runtime
        .spaces()
        .ok_or_else(|| AppError::NotFound(format!("space `{id}` is not in this build")))?;
    let backup = spaces.uninstall(&id).await?;
    Ok(Json(json!({ "id": id, "backup": backup })))
}
