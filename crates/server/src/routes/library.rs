//! The operator's uploads to a Project Library.
use axum::{
    extract::{Path, State},
    Json,
};
use rushdino_agent::library::uploads;
use rushdino_common::Result;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::state::AppState;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UploadRequest {
    pub path: String,
    pub text: String,
}

pub async fn uploads(Path(id): Path<String>, State(state): State<AppState>) -> Result<Json<Value>> {
    crate::project_store::ensure_project(state.pool().as_ref(), &id).await?;
    let items = uploads::list(&state.config().data_dir, &id).await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn upload_text(
    Path((id, name)): Path<(String, String)>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    crate::project_store::ensure_project(state.pool().as_ref(), &id).await?;
    let text = uploads::read_text(&state.config().data_dir, &id, &name).await?;
    Ok(Json(json!({ "name": name, "text": text })))
}

pub async fn upload(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<UploadRequest>,
) -> Result<Json<Value>> {
    crate::project_store::ensure_project(state.pool().as_ref(), &id).await?;
    let upload = uploads::store(
        &state.config().data_dir,
        &id,
        std::path::Path::new(&request.path),
        &request.text,
    )
    .await?;
    Ok(Json(json!({ "upload": upload })))
}
