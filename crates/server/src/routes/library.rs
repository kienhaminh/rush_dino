//! The operator's Pinned Documents and uploads of a Project.
use axum::{
    extract::{Path, State},
    Json,
};
use rushdino_agent::library::{pins::Pins, uploads, Library};
use rushdino_common::{AppError, Result};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::state::AppState;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PinRequest {
    pub path: String,
}

async fn pins(state: &AppState, project: &str) -> Result<Pins> {
    let pool = state.pool();
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM projects WHERE id = ?)")
        .bind(project)
        .fetch_one(pool.as_ref())
        .await?;
    if !exists {
        return Err(AppError::NotFound(format!("project {project} not found")));
    }
    Ok(Pins::new(
        pool.as_ref().clone(),
        state.config().data_dir.clone(),
    ))
}

pub async fn list(Path(id): Path<String>, State(state): State<AppState>) -> Result<Json<Value>> {
    let pins = pins(&state, &id).await?;
    let pinned = rushdino_agent::library::pins::render(&pins.inputs(&id).await?);
    Ok(Json(json!({
        "items": pins.list(&id).await?,
        "estimatedTokens": rushdino_agent::library::pins::estimate_tokens(&pinned),
        "capTokens": rushdino_agent::library::pins::PINNED_TOKEN_CAP,
    })))
}

pub async fn pin(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<PinRequest>,
) -> Result<Json<Value>> {
    let pins = pins(&state, &id).await?;
    let library = Library::new(
        state.pool().as_ref().clone(),
        state.config().data_dir.clone(),
        None,
    );
    let roots: Vec<_> = library
        .roots(&id)
        .await?
        .into_iter()
        .map(|root| root.path)
        .collect();
    let path = pins.pin(&id, &request.path, &roots).await?;
    Ok(Json(json!({ "path": path })))
}

pub async fn unpin(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<PinRequest>,
) -> Result<Json<Value>> {
    if !pins(&state, &id).await?.unpin(&id, &request.path).await? {
        return Err(AppError::NotFound(format!(
            "{} is not pinned",
            request.path
        )));
    }
    Ok(Json(json!({ "ok": true })))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UploadRequest {
    pub path: String,
    pub text: String,
}

pub async fn uploads(Path(id): Path<String>, State(state): State<AppState>) -> Result<Json<Value>> {
    pins(&state, &id).await?;
    let items = uploads::list(&state.config().data_dir, &id).await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn upload(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<UploadRequest>,
) -> Result<Json<Value>> {
    pins(&state, &id).await?;
    let upload = uploads::store(
        &state.config().data_dir,
        &id,
        std::path::Path::new(&request.path),
        &request.text,
    )
    .await?;
    Ok(Json(json!({ "upload": upload })))
}
