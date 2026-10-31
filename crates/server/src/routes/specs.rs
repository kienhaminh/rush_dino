//! The operator's view and decisions on a Project's Specs.
use axum::{
    extract::{Path, State},
    http::HeaderMap,
    Json,
};
use rushdino_agent::{
    caller::{Caller, CALLER_HEADER},
    specs::{Decision, SpecStore},
};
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

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DraftRequest {
    pub title: Option<String>,
    pub content: String,
}

/// Who writes a draft: the agent named by the caller header, or the operator. An agent working
/// in a Project cannot write another Project's Specs.
fn author(headers: &HeaderMap, project: &str) -> Result<String> {
    let caller = headers
        .get(CALLER_HEADER)
        .and_then(|value| value.to_str().ok())
        .and_then(Caller::decode);
    match caller {
        Some(caller) if caller.project.as_deref().is_some_and(|own| own != project) => {
            Err(AppError::Validation(format!(
                "this agent works in another Project; it cannot change Project {project}'s Specs"
            )))
        }
        Some(caller) => Ok(format!("agent:{}", caller.actor)),
        None => Ok(OPERATOR.to_owned()),
    }
}

async fn store(state: &AppState, project: &str) -> Result<SpecStore> {
    let pool = state.pool();
    crate::project_store::ensure_project(pool.as_ref(), project).await?;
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

/// Opens or replaces the Spec's one open draft.
pub async fn draft(
    Path((id, slug)): Path<(String, String)>,
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<DraftRequest>,
) -> Result<Json<Value>> {
    let author = author(&headers, &id)?;
    let revision = store(&state, &id)
        .await?
        .draft(
            &id,
            &slug,
            request.title.as_deref(),
            &request.content,
            &author,
        )
        .await?;
    Ok(Json(json!({ "revision": revision })))
}

/// Sends the open draft for the operator's approval.
pub async fn submit(
    Path((id, slug)): Path<(String, String)>,
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    author(&headers, &id)?;
    let revision = store(&state, &id).await?.submit(&id, &slug).await?;
    Ok(Json(json!({ "revision": revision })))
}
