//! The operator's view and decisions on a Project's Specs.
use axum::{
    extract::{Path, State},
    Json,
};
use rushdino_agent::specs::{Decision, SpecStore};
use rushdino_common::{AppError, Result};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::state::AppState;

const OPERATOR: &str = "operator";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionRequest {
    pub decision: String,
    pub note: Option<String>,
}

async fn store(state: &AppState, project: &str) -> Result<SpecStore> {
    let pool = state.pool();
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM projects WHERE id = ?)")
        .bind(project)
        .fetch_one(pool.as_ref())
        .await?;
    if !exists {
        return Err(AppError::NotFound(format!("project {project} not found")));
    }
    Ok(SpecStore::new(
        pool.as_ref().clone(),
        state.config().data_dir.clone(),
    ))
}

pub async fn list(Path(id): Path<String>, State(state): State<AppState>) -> Result<Json<Value>> {
    let specs = store(&state, &id).await?.list(&id).await?;
    Ok(Json(json!({ "items": specs })))
}

pub async fn get(
    Path((id, slug)): Path<(String, String)>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    Ok(Json(json!(
        store(&state, &id).await?.detail(&id, &slug).await?
    )))
}

pub async fn decide(
    Path((id, slug, revision)): Path<(String, String, String)>,
    State(state): State<AppState>,
    Json(request): Json<DecisionRequest>,
) -> Result<Json<Value>> {
    let decision = Decision::parse(&request.decision)?;
    let note = request
        .note
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty());
    if decision != Decision::Approve && note.is_none() {
        return Err(AppError::Validation(
            "a note is required to request changes or reject".to_owned(),
        ));
    }
    let revision = store(&state, &id)
        .await?
        .decide(&id, &slug, &revision, decision, note, OPERATOR)
        .await?;
    Ok(Json(json!({ "revision": revision })))
}

pub async fn retire(
    Path((id, slug)): Path<(String, String)>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    Ok(Json(json!(
        store(&state, &id)
            .await?
            .retire(&id, &slug, OPERATOR)
            .await?
    )))
}

pub async fn reinstate(
    Path((id, slug)): Path<(String, String)>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    Ok(Json(json!(
        store(&state, &id).await?.reinstate(&id, &slug).await?
    )))
}
