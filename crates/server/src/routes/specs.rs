//! The operator's view and decisions on a Project's Specs.
use axum::{
    extract::{Path, State},
    Json,
};
use rushdino_agent::{
    caller::{self, OPERATOR},
    specs::{Decision, SpecStore},
};
use rushdino_common::Result;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::state::AppState;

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

/// Who writes a draft: the calling agent, or the operator. An agent working in a Project cannot
/// write another Project's Specs.
fn author(agent: &crate::routes::RequestCaller, project: &str) -> Result<String> {
    let caller = agent.caller();
    caller::bind_project(caller.as_ref(), Some(project))?;
    Ok(caller::author(caller.as_ref()))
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
    agent: crate::routes::RequestCaller,
    Json(request): Json<DecisionRequest>,
) -> Result<Json<Value>> {
    caller::operator_only(agent.caller().as_ref(), "deciding a Spec revision")?;
    let decision = Decision::parse(&request.decision)?;
    let revision = store(&state, &id)
        .await?
        .decide(
            &id,
            &slug,
            &revision,
            decision,
            request.note.as_deref(),
            OPERATOR,
        )
        .await?;
    Ok(Json(json!({ "revision": revision })))
}

pub async fn retire(
    Path((id, slug)): Path<(String, String)>,
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
) -> Result<Json<Value>> {
    caller::operator_only(agent.caller().as_ref(), "retiring a Spec")?;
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
    agent: crate::routes::RequestCaller,
) -> Result<Json<Value>> {
    caller::operator_only(agent.caller().as_ref(), "reinstating a Spec")?;
    Ok(Json(json!(
        store(&state, &id).await?.reinstate(&id, &slug).await?
    )))
}

/// Opens or replaces the Spec's one open draft.
pub async fn draft(
    Path((id, slug)): Path<(String, String)>,
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
    Json(request): Json<DraftRequest>,
) -> Result<Json<Value>> {
    let author = author(&agent, &id)?;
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
    agent: crate::routes::RequestCaller,
) -> Result<Json<Value>> {
    author(&agent, &id)?;
    let revision = store(&state, &id).await?.submit(&id, &slug).await?;
    Ok(Json(json!({ "revision": revision })))
}
