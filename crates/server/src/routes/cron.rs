use axum::{
    extract::{Path, Query, State},
    Json,
};
use serde::Deserialize;

use rushdino_agent::{CreateCronJobInput, CronTargetInput, UpdateCronJobInput};
use rushdino_common::Result;

use crate::state::AppState;

fn authorize_task_target(
    target: &CronTargetInput,
    agent: &crate::routes::RequestCaller,
) -> Result<()> {
    if let CronTargetInput::Task { project_id, .. } = target {
        let caller = agent.caller();
        rushdino_agent::caller::may_control(caller.as_ref(), "Tasks")?;
        if let Some(caller) = caller.as_ref() {
            caller.permission_policy.ensure_supported()?;
        }
        rushdino_agent::caller::bind_project(caller.as_ref(), Some(project_id))?;
    }
    Ok(())
}

fn ensure_task_visible(
    target: &CronTargetInput,
    agent: &crate::routes::RequestCaller,
) -> Result<()> {
    if let CronTargetInput::Task { project_id, .. } = target {
        rushdino_agent::caller::ensure_sees(agent.caller().as_ref(), Some(project_id), "Cron job")?;
    }
    Ok(())
}

fn visible_runs(
    runs: Vec<rushdino_agent::CronRunRecord>,
    agent: &crate::routes::RequestCaller,
) -> Vec<rushdino_agent::CronRunRecord> {
    let caller = agent.caller();
    runs.into_iter()
        .filter(|run| match &run.visibility_project {
            Some(Some(project)) => rushdino_agent::caller::sees(caller.as_ref(), Some(project)),
            Some(None) => true,
            None => caller
                .as_ref()
                .and_then(|caller| caller.project.as_ref())
                .is_none(),
        })
        .collect()
}

#[derive(Debug, Deserialize)]
pub struct CronRunsQuery {
    pub limit: Option<i64>,
}

pub async fn list_cron_jobs(
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
) -> Result<Json<serde_json::Value>> {
    let engine = state.engine()?;
    let items: Vec<_> = engine
        .list_cron_jobs()
        .await?
        .into_iter()
        .filter(|job| ensure_task_visible(&job.target, &agent).is_ok())
        .collect();
    Ok(Json(serde_json::json!({ "items": items })))
}

pub async fn get_cron_job(
    Path(id): Path<String>,
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
) -> Result<Json<serde_json::Value>> {
    let engine = state.engine()?;
    let _guard = engine.lock_cron_authorization().await;
    let job = engine.get_cron_job(&id).await?;
    ensure_task_visible(&job.target, &agent)?;
    let runs = visible_runs(engine.list_cron_runs(&id, 20).await?, &agent);
    Ok(Json(serde_json::json!({ "job": job, "runs": runs })))
}

pub async fn create_cron_job(
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
    Json(payload): Json<CreateCronJobInput>,
) -> Result<Json<rushdino_agent::CronJobRecord>> {
    authorize_task_target(&payload.target, &agent)?;
    let engine = state.engine()?;
    let job = engine.create_cron_job(payload).await?;
    Ok(Json(job))
}

pub async fn update_cron_job(
    Path(id): Path<String>,
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
    Json(payload): Json<UpdateCronJobInput>,
) -> Result<Json<rushdino_agent::CronJobRecord>> {
    let engine = state.engine()?;
    let _guard = engine.lock_cron_authorization().await;
    let existing = engine.get_cron_job(&id).await?;
    authorize_task_target(&existing.target, &agent)?;
    if let Some(target) = &payload.target {
        authorize_task_target(target, &agent)?;
    }
    let job = engine.update_cron_job(&id, payload).await?;
    Ok(Json(job))
}

pub async fn pause_cron_job(
    Path(id): Path<String>,
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
) -> Result<Json<rushdino_agent::CronJobRecord>> {
    let engine = state.engine()?;
    let _guard = engine.lock_cron_authorization().await;
    authorize_task_target(&engine.get_cron_job(&id).await?.target, &agent)?;
    let job = engine.pause_cron_job(&id).await?;
    Ok(Json(job))
}

pub async fn resume_cron_job(
    Path(id): Path<String>,
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
) -> Result<Json<rushdino_agent::CronJobRecord>> {
    let engine = state.engine()?;
    let _guard = engine.lock_cron_authorization().await;
    authorize_task_target(&engine.get_cron_job(&id).await?.target, &agent)?;
    let job = engine.resume_cron_job(&id).await?;
    Ok(Json(job))
}

pub async fn run_cron_job(
    Path(id): Path<String>,
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
) -> Result<Json<serde_json::Value>> {
    let engine = state.engine()?;
    let target = {
        let _guard = engine.lock_cron_authorization().await;
        let target = engine.get_cron_job(&id).await?.target;
        authorize_task_target(&target, &agent)?;
        target
    };
    let (job, session_id, workflow_id, task_id) =
        engine.run_cron_job_expected(&id, "manual", &target).await?;
    ensure_task_visible(&job.target, &agent)?;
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
    let _guard = engine.lock_cron_authorization().await;
    authorize_task_target(&engine.get_cron_job(&id).await?.target, &agent)?;
    engine.delete_cron_job(&id).await?;
    Ok(Json(serde_json::json!({ "deleted": true })))
}

pub async fn list_cron_runs(
    Path(id): Path<String>,
    Query(query): Query<CronRunsQuery>,
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
) -> Result<Json<serde_json::Value>> {
    let engine = state.engine()?;
    let _guard = engine.lock_cron_authorization().await;
    ensure_task_visible(&engine.get_cron_job(&id).await?.target, &agent)?;
    let runs = visible_runs(
        engine
            .list_cron_runs(&id, query.limit.unwrap_or(20))
            .await?,
        &agent,
    );
    Ok(Json(serde_json::json!({ "items": runs })))
}
