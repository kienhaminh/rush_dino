//! Routes for the Research Space (`builtin:research`): projects, experiment branches, and
//! Main-led experiment turns (docs/features/research.md).
//! Shared domain queries, git helpers, and run/paper recording live in `crate::spaces::research`.

use axum::{
    extract::{Path as AxumPath, Query, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use rushdino_common::Result;

use crate::routes::common::DeleteAck;
pub use crate::spaces::research::{CreateExperimentRequest, SendExperimentMessageRequest};
use crate::spaces::research::{
    CreatePaperRequest, ResearchExperiment, ResearchPaper, ResearchProject, ResearchRun, RunInput,
    UpdateExperimentRequest,
};
use crate::state::AppState;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateProjectRequest {
    pub path: String,
    pub name: Option<String>,
    pub primary_metric: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProjectRequest {
    pub name: Option<String>,
    pub primary_metric: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListExperimentsQuery {
    pub project_id: Option<String>,
    pub status: Option<String>,
}

// ---- Projects -------------------------------------------------------------------------------

pub async fn list_projects(State(state): State<AppState>) -> Result<Json<Value>> {
    let items = state.research_store().list_projects().await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn create_project(
    State(state): State<AppState>,
    Json(payload): Json<CreateProjectRequest>,
) -> Result<Json<ResearchProject>> {
    let runtime_home = state.config().data_dir.clone();
    Ok(Json(
        state
            .research_store()
            .create_project(
                &runtime_home,
                &payload.path,
                payload.name.as_deref(),
                payload.primary_metric.as_deref(),
            )
            .await?,
    ))
}

pub async fn get_project(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    Ok(Json(
        state
            .research_store()
            .get_project(state.runtime.agent_runtime().as_ref(), &id)
            .await?,
    ))
}

pub async fn update_project(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<UpdateProjectRequest>,
) -> Result<Json<ResearchProject>> {
    Ok(Json(
        state
            .research_store()
            .update_project(&id, payload.name.as_deref(), payload.primary_metric.as_deref())
            .await?,
    ))
}

pub async fn delete_project(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<DeleteAck>> {
    state
        .research_store()
        .delete_project(state.runtime.background_processes().as_ref(), &id)
        .await?;
    Ok(Json(DeleteAck::new(id)))
}

// ---- Experiments ----------------------------------------------------------------------------

pub async fn list_experiments(
    State(state): State<AppState>,
    Query(query): Query<ListExperimentsQuery>,
) -> Result<Json<Value>> {
    let project = query.project_id.as_deref().filter(|s| !s.trim().is_empty());
    let items = state
        .research_store()
        .list_experiments(
            state.runtime.agent_runtime().as_ref(),
            project,
            query.status.as_deref(),
        )
        .await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn create_experiment(
    State(state): State<AppState>,
    Json(payload): Json<CreateExperimentRequest>,
) -> Result<Json<ResearchExperiment>> {
    Ok(Json(
        state
            .research_store()
            .create_experiment(&state.runtime, &state.operator.principal().id, payload)
            .await?,
    ))
}

pub async fn get_experiment(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    Ok(Json(
        state
            .research_store()
            .get_experiment(state.runtime.agent_runtime().as_ref(), &id)
            .await?,
    ))
}

pub async fn update_experiment(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<UpdateExperimentRequest>,
) -> Result<Json<ResearchExperiment>> {
    Ok(Json(
        state
            .research_store()
            .update_experiment(state.runtime.agent_runtime().as_ref(), &id, payload)
            .await?,
    ))
}

pub async fn delete_experiment(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<DeleteAck>> {
    state
        .research_store()
        .delete_experiment(state.runtime.background_processes().as_ref(), &id)
        .await?;
    Ok(Json(DeleteAck::new(id)))
}

pub async fn send_experiment_message(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<SendExperimentMessageRequest>,
) -> Result<Json<Value>> {
    Ok(Json(
        state
            .research_store()
            .send_experiment_message(&state.runtime, &state.operator.principal().id, &id, payload)
            .await?,
    ))
}

// ---- Runs -----------------------------------------------------------------------------------

pub async fn create_run(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<RunInput>,
) -> Result<Json<ResearchRun>> {
    Ok(Json(state.research_store().create_run(&id, payload).await?))
}

pub async fn update_run(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<RunInput>,
) -> Result<Json<ResearchRun>> {
    Ok(Json(state.research_store().update_run(&id, payload).await?))
}

// ---- Papers ---------------------------------------------------------------------------------

pub async fn create_paper(
    AxumPath(project_id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<CreatePaperRequest>,
) -> Result<Json<ResearchPaper>> {
    Ok(Json(
        state
            .research_store()
            .create_paper(&project_id, payload)
            .await?,
    ))
}
