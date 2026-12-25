//! Operator routes for global heartbeat and runtime watchdog settings.

use axum::{extract::State, Json};
use serde::{Deserialize, Serialize};

use rushdino_agent::{HeartbeatSettings, HeartbeatSettingsStore};
use rushdino_common::Result;

use crate::state::AppState;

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

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateHeartbeatSettingsBody {
    pub enabled: Option<bool>,
    pub self_heal_enabled: Option<bool>,
    pub reconcile_interval_secs: Option<i64>,
}

pub async fn get_settings(State(state): State<AppState>) -> Result<Json<HeartbeatSettingsDto>> {
    let store = HeartbeatSettingsStore::new(state.pool().as_ref().clone());
    Ok(Json(store.get().await?.into()))
}

pub async fn update_settings(
    State(state): State<AppState>,
    Json(body): Json<UpdateHeartbeatSettingsBody>,
) -> Result<Json<HeartbeatSettingsDto>> {
    let store = HeartbeatSettingsStore::new(state.pool().as_ref().clone());
    let updated = store
        .update(
            body.enabled,
            body.self_heal_enabled,
            body.reconcile_interval_secs,
        )
        .await?;
    Ok(Json(updated.into()))
}
