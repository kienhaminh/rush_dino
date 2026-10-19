//! The operator's uploads to a Project Library.
use axum::{
    extract::{Path, Query, State},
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

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentTextQuery {
    pub root: String,
    pub path: String,
}

pub async fn documents(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    crate::project_store::ensure_project(state.pool().as_ref(), &id).await?;
    let library = rushdino_agent::library::Library::new(
        (*state.pool()).clone(),
        state.config().data_dir.clone(),
        None,
    );
    let mut refresh_warnings = Vec::new();
    if let Err(error) = library.refresh_documents(&id).await {
        refresh_warnings.push(format!("Library search index refresh failed: {error}"));
    }
    let roots = library.roots(&id).await?;
    let listing =
        tokio::task::spawn_blocking(move || rushdino_agent::library::documents::list(&roots))
            .await
            .map_err(|error| {
                rushdino_common::AppError::Agent(format!("document scan failed: {error}"))
            })?;
    let mut warnings = refresh_warnings;
    warnings.extend(listing.warnings);
    Ok(Json(
        json!({"items": listing.items, "warnings": warnings, "truncated": listing.truncated}),
    ))
}

pub async fn document_text(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Query(query): Query<DocumentTextQuery>,
) -> Result<Json<Value>> {
    crate::project_store::ensure_project(state.pool().as_ref(), &id).await?;
    let library = rushdino_agent::library::Library::new(
        (*state.pool()).clone(),
        state.config().data_dir.clone(),
        None,
    );
    let roots = library.roots(&id).await?;
    let root = rushdino_agent::library::documents::root_by_id(&roots, &query.root)
        .ok_or_else(|| rushdino_common::AppError::NotFound("linked root not found".into()))?;
    let path = query.path.clone();
    let root_id = root.name.clone();
    let text =
        tokio::task::spawn_blocking(move || rushdino_agent::library::documents::read(&root, &path))
            .await
            .map_err(|error| {
                rushdino_common::AppError::Agent(format!("document read failed: {error}"))
            })??;
    Ok(Json(
        json!({"root": root_id, "path": query.path, "text": text}),
    ))
}

/// The outdated marks and link repairs that stand on the Project's Library documents as they
/// are now.
pub async fn marks(Path(id): Path<String>, State(state): State<AppState>) -> Result<Json<Value>> {
    crate::project_store::ensure_project(state.pool().as_ref(), &id).await?;
    let library = rushdino_agent::library::Library::new(
        (*state.pool()).clone(),
        state.config().data_dir.clone(),
        None,
    );
    let marks = library.marks(&id).await?;
    Ok(Json(json!({ "marks": marks })))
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
