use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use rushdino_agent::caller;
use rushdino_common::{models::LOCAL_CONVERSATION_OWNER_ID, Result};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    project_store::{self, ensure_project, NewProject, ProjectChanges, ProjectFolder},
    state::AppState,
};

pub use crate::project_store::ProjectSummary;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkWorkflowRequest {
    pub workflow_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddFolderRequest {
    pub path: String,
    pub name: Option<String>,
}

pub async fn list_projects(State(state): State<AppState>) -> Result<Json<Value>> {
    let items = project_store::list_projects(state.pool().as_ref()).await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn create_project(
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
    Json(payload): Json<NewProject>,
) -> Result<(StatusCode, Json<ProjectSummary>)> {
    caller::outside_project(agent.caller().as_ref(), "creating a Project")?;
    let item =
        project_store::create_project(state.pool().as_ref(), &state.config().data_dir, payload)
            .await?;
    Ok((StatusCode::CREATED, Json(item)))
}

pub async fn get_project(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    let engine = state.engine()?;
    Ok(Json(
        project_store::project_detail(
            state.pool().as_ref(),
            &state.config().data_dir,
            &engine,
            &id,
        )
        .await?,
    ))
}

pub async fn list_project_conversations(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    ensure_project(state.pool().as_ref(), &id).await?;
    let items = state
        .engine()?
        .list_project_conversations(LOCAL_CONVERSATION_OWNER_ID, &id)
        .await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn update_project(
    Path(id): Path<String>,
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
    Json(payload): Json<ProjectChanges>,
) -> Result<Json<ProjectSummary>> {
    caller::bind_project(agent.caller().as_ref(), Some(&id))?;
    let summary = project_store::update_project(
        state.pool().as_ref(),
        &state.config().data_dir,
        &id,
        payload,
    )
    .await?;
    if let Some(engine) = state.engine_opt() {
        engine.invalidate_pending_epoch_cache();
    }
    Ok(Json(summary))
}

pub async fn delete_project(
    Path(id): Path<String>,
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
) -> Result<Json<Value>> {
    caller::bind_project(agent.caller().as_ref(), Some(&id))?;
    rushdino_agent::project_removal::remove_project(state.pool().as_ref(), &id).await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn list_project_folders(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    let pool = state.pool();
    ensure_project(pool.as_ref(), &id).await?;
    let items = project_store::list_folders(pool.as_ref(), &id).await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn add_project_folder(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<AddFolderRequest>,
) -> Result<(StatusCode, Json<ProjectFolder>)> {
    let (folder, created) = project_store::link_folder(
        state.pool().as_ref(),
        &state.config().data_dir,
        &id,
        &payload.path,
        payload.name,
    )
    .await?;
    if let Some(engine) = state.engine_opt() {
        engine.invalidate_pending_epoch_cache();
    }
    let status = if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(folder)))
}

pub async fn delete_project_folder(
    Path((id, folder_id)): Path<(String, String)>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    rushdino_agent::project_removal::remove_project_folder(state.pool().as_ref(), &id, &folder_id)
        .await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn list_project_workflows(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    let items = project_store::list_project_workflows(state.pool().as_ref(), &id).await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn link_project_workflow(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<LinkWorkflowRequest>,
) -> Result<Json<Value>> {
    project_store::link_workflow(state.pool().as_ref(), &id, &payload.workflow_id).await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn unlink_project_workflow(
    Path((id, workflow_id)): Path<(String, String)>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    project_store::unlink_workflow(state.pool().as_ref(), &id, &workflow_id).await?;
    Ok(Json(json!({ "ok": true })))
}
