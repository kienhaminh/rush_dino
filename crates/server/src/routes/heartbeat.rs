//! Operator routes for global heartbeat/reconciler settings and Board assignment follow-ups.
//! Long-horizon goals live in `/api/agent-loops` with the rest of unified scheduling.

use axum::{
    extract::{Path, State},
    Json,
};
use serde::{Deserialize, Serialize};

use rushdino_agent::{Goal, HeartbeatSettings, HeartbeatStore};
use rushdino_common::{AppError, Result};

use crate::{routes::common::DeleteAck, state::AppState};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HeartbeatSettingsDto {
    pub enabled: bool,
    pub self_heal_enabled: bool,
    pub reconcile_interval_secs: i64,
}

impl From<HeartbeatSettings> for HeartbeatSettingsDto {
    fn from(s: HeartbeatSettings) -> Self {
        Self {
            enabled: s.enabled,
            self_heal_enabled: s.self_heal_enabled,
            reconcile_interval_secs: s.reconcile_interval_secs,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HeartbeatGoalDto {
    pub id: String,
    pub chat_id: String,
    pub task_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task_title: Option<String>,
    pub request: String,
    pub mode: String,
    pub condition: String,
    pub wake_at: String,
    pub status: String,
    pub blocker: Option<String>,
}

impl HeartbeatGoalDto {
    fn from_goal(g: Goal, task_title: Option<String>) -> Self {
        Self {
            id: g.id,
            chat_id: g.chat_id,
            task_id: g.task_id,
            task_title,
            request: g.request,
            mode: g.mode,
            condition: g.condition,
            wake_at: g.wake_at,
            status: g.status,
            blocker: g.blocker,
        }
    }
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateHeartbeatGoalBody {
    pub status: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateHeartbeatSettingsBody {
    pub enabled: Option<bool>,
    pub self_heal_enabled: Option<bool>,
    pub reconcile_interval_secs: Option<i64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HeartbeatGoalsResponse {
    pub goals: Vec<HeartbeatGoalDto>,
}

pub async fn list_goals(State(state): State<AppState>) -> Result<Json<HeartbeatGoalsResponse>> {
    let store = HeartbeatStore::new(state.pool().as_ref().clone());
    let goals = store
        .list_all_with_titles()
        .await?
        .into_iter()
        .map(|(g, title)| HeartbeatGoalDto::from_goal(g, title))
        .collect();
    Ok(Json(HeartbeatGoalsResponse { goals }))
}

pub async fn update_goal(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateHeartbeatGoalBody>,
) -> Result<Json<HeartbeatGoalDto>> {
    let store = HeartbeatStore::new(state.pool().as_ref().clone());
    let status = body
        .status
        .as_deref()
        .ok_or_else(|| AppError::Validation("status is required".into()))?;
    let goal = store.update_status_operator(&id, status).await?;
    let title = store.task_title(&goal.task_id).await?;
    Ok(Json(HeartbeatGoalDto::from_goal(goal, title)))
}

pub async fn delete_goal(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<DeleteAck>> {
    let store = HeartbeatStore::new(state.pool().as_ref().clone());
    let deleted = store.delete(&id).await?;
    if !deleted {
        return Err(AppError::NotFound("heartbeat follow-up not found".into()));
    }
    Ok(Json(DeleteAck { id, deleted: true }))
}

pub async fn get_settings(State(state): State<AppState>) -> Result<Json<HeartbeatSettingsDto>> {
    let store = HeartbeatStore::new(state.pool().as_ref().clone());
    Ok(Json(store.settings().await?.into()))
}

pub async fn update_settings(
    State(state): State<AppState>,
    Json(body): Json<UpdateHeartbeatSettingsBody>,
) -> Result<Json<HeartbeatSettingsDto>> {
    let store = HeartbeatStore::new(state.pool().as_ref().clone());
    let updated = store
        .update_settings(
            body.enabled,
            body.self_heal_enabled,
            body.reconcile_interval_secs,
        )
        .await?;
    Ok(Json(updated.into()))
}
