//! Operator CRUD, manual execution, and run history endpoints for scheduled routines (`/api/routines`).
use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use chrono::Utc;
use rushdino_agent::{
    constants::ROUTINE_RUNS_DEFAULT_LIMIT,
    routine::{NewRoutine, Routine, RoutineRun, RoutineSchedule, RoutineUpdate},
};
use rushdino_common::{AppError, Result};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{constants::MAIN_BOT_ID, runtime::run_routine, state::AppState};

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RoutinesQuery {
    #[serde(alias = "agentId")]
    pub bot_id: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct RunsQuery {
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CreateRequest {
    #[serde(default, alias = "agentId")]
    pub bot_id: Option<String>,
    pub name: String,
    pub prompt: String,
    pub schedule_kind: String,
    pub run_at: Option<String>,
    pub after_secs: Option<i64>,
    pub interval_secs: Option<u64>,
    pub cron_expr: Option<String>,
    pub timezone: Option<String>,
    pub quiet_if_empty: Option<bool>,
    pub enabled: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UpdateRequest {
    pub name: Option<String>,
    pub prompt: Option<String>,
    pub schedule_kind: Option<String>,
    pub run_at: Option<String>,
    pub after_secs: Option<i64>,
    pub interval_secs: Option<u64>,
    pub cron_expr: Option<String>,
    pub timezone: Option<String>,
    pub quiet_if_empty: Option<bool>,
    pub enabled: Option<bool>,
}

pub(crate) async fn list(
    State(state): State<AppState>,
    Query(query): Query<RoutinesQuery>,
) -> Result<Json<Value>> {
    let items = state.routines.list(query.bot_id.as_deref()).await?;
    Ok(Json(json!({ "items": items })))
}

pub(crate) async fn create(
    State(state): State<AppState>,
    Json(body): Json<CreateRequest>,
) -> Result<(StatusCode, Json<Routine>)> {
    let now = Utc::now();
    let bot_id = body
        .bot_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(MAIN_BOT_ID)
        .to_owned();
    // Ensure referenced bot exists before saving.
    let _ = state.bots.get(&bot_id).await?;
    let schedule = RoutineSchedule::from_parts(
        &body.schedule_kind,
        body.run_at.as_deref(),
        body.after_secs,
        body.interval_secs,
        body.cron_expr.as_deref(),
        body.timezone.as_deref(),
        now,
    )?;
    let routine = state
        .routines
        .create(
            NewRoutine {
                bot_id,
                name: body.name,
                prompt: body.prompt,
                schedule,
                quiet_if_empty: body.quiet_if_empty.unwrap_or(true),
                enabled: body.enabled.unwrap_or(true),
            },
            now,
        )
        .await?;
    Ok((StatusCode::CREATED, Json(routine)))
}

pub(crate) async fn get(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Routine>> {
    let routine = state
        .routines
        .get(&id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("routine '{id}' not found")))?;
    Ok(Json(routine))
}

pub(crate) async fn update(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(body): Json<UpdateRequest>,
) -> Result<Json<Routine>> {
    let now = Utc::now();
    let schedule = match body.schedule_kind.as_deref() {
        Some(kind) => Some(RoutineSchedule::from_parts(
            kind,
            body.run_at.as_deref(),
            body.after_secs,
            body.interval_secs,
            body.cron_expr.as_deref(),
            body.timezone.as_deref(),
            now,
        )?),
        None => None,
    };
    let routine = state
        .routines
        .update(
            &id,
            RoutineUpdate {
                name: body.name,
                prompt: body.prompt,
                schedule,
                quiet_if_empty: body.quiet_if_empty,
                enabled: body.enabled,
            },
            now,
        )
        .await?;
    Ok(Json(routine))
}

pub(crate) async fn delete(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    if !state.routines.delete(&id).await? {
        return Err(AppError::NotFound(format!("routine '{id}' not found")));
    }
    Ok(Json(json!({ "deleted": id })))
}

pub(crate) async fn run(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<RoutineRun>> {
    let run = run_routine(&state, &id).await?;
    Ok(Json(run))
}

pub(crate) async fn runs(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Query(query): Query<RunsQuery>,
) -> Result<Json<Value>> {
    if state.routines.get(&id).await?.is_none() {
        return Err(AppError::NotFound(format!("routine '{id}' not found")));
    }
    let limit = query.limit.unwrap_or(ROUTINE_RUNS_DEFAULT_LIMIT);
    let items = state.routines.list_runs(&id, limit).await?;
    Ok(Json(json!({ "items": items })))
}
