use axum::{
    extract::{Path, Query, State},
    Json,
};
use serde::Deserialize;

use rushdino_agent::{CreateCronJobInput, UpdateCronJobInput};
use rushdino_common::Result;

use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct CronRunsQuery {
    pub limit: Option<i64>,
}

pub async fn list_cron_jobs(
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
) -> Result<Json<serde_json::Value>> {
    let engine = state.engine()?;
    let items = engine.list_cron_jobs(agent.caller().as_ref()).await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

pub async fn get_cron_job(
    Path(id): Path<String>,
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
) -> Result<Json<serde_json::Value>> {
    let engine = state.engine()?;
    let (job, runs) = engine.get_cron_job(&id, agent.caller().as_ref()).await?;
    Ok(Json(serde_json::json!({ "job": job, "runs": runs })))
}

pub async fn create_cron_job(
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
    Json(payload): Json<CreateCronJobInput>,
) -> Result<Json<rushdino_agent::CronJobRecord>> {
    let engine = state.engine()?;
    let job = engine
        .create_cron_job(payload, agent.caller().as_ref())
        .await?;
    Ok(Json(job))
}

pub async fn update_cron_job(
    Path(id): Path<String>,
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
    Json(payload): Json<UpdateCronJobInput>,
) -> Result<Json<rushdino_agent::CronJobRecord>> {
    let engine = state.engine()?;
    let job = engine
        .update_cron_job(&id, payload, agent.caller().as_ref())
        .await?;
    Ok(Json(job))
}

pub async fn pause_cron_job(
    Path(id): Path<String>,
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
) -> Result<Json<rushdino_agent::CronJobRecord>> {
    let engine = state.engine()?;
    let job = engine.pause_cron_job(&id, agent.caller().as_ref()).await?;
    Ok(Json(job))
}

pub async fn resume_cron_job(
    Path(id): Path<String>,
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
) -> Result<Json<rushdino_agent::CronJobRecord>> {
    let engine = state.engine()?;
    let job = engine.resume_cron_job(&id, agent.caller().as_ref()).await?;
    Ok(Json(job))
}

pub async fn run_cron_job(
    Path(id): Path<String>,
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
) -> Result<Json<serde_json::Value>> {
    let engine = state.engine()?;
    let (job, session_id, workflow_id, task_id) = engine
        .run_cron_job(&id, "manual", agent.caller().as_ref())
        .await?;
    Ok(Json(serde_json::json!({
        "job": job,
        "sessionId": session_id,
        "workflowId": workflow_id,
        "taskId": task_id,
    })))
}

pub async fn delete_cron_job(
    Path(id): Path<String>,
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
) -> Result<Json<serde_json::Value>> {
    let engine = state.engine()?;
    engine.delete_cron_job(&id, agent.caller().as_ref()).await?;
    Ok(Json(serde_json::json!({ "deleted": true })))
}

pub async fn list_cron_runs(
    Path(id): Path<String>,
    Query(query): Query<CronRunsQuery>,
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
) -> Result<Json<serde_json::Value>> {
    let engine = state.engine()?;
    let runs = engine
        .list_cron_runs(&id, query.limit.unwrap_or(20), agent.caller().as_ref())
        .await?;
    Ok(Json(serde_json::json!({ "items": runs })))
}
