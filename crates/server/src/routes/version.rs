//! Version update API routes.
//!
//! Provides endpoints for checking for updates, triggering upgrades,
//! restarting the service, and skipping versions.

use axum::{extract::State, Json};
use serde::Deserialize;
use serde_json::json;

use rushdino_common::init;
use rushdino_common::release_check::{
    add_skipped_version, cached_version_check, load_skipped_versions,
};
use rushdino_common::Result;

use crate::state::AppState;

// ---------------------------------------------------------------------------
// GET /api/version/check
// ---------------------------------------------------------------------------

/// Check for available updates. Returns a [`VersionCheckResult`] as JSON.
///
/// Skipped versions are loaded from `~/.rushdino/skipped_versions.json` so
/// that previously dismissed updates are marked as such.
pub async fn check_version(_state: State<AppState>) -> Result<Json<serde_json::Value>> {
    let home = init::default_home_dir();
    let skipped = load_skipped_versions(&home);
    let result = cached_version_check(&skipped).await?;
    Ok(Json(json!(result)))
}

// ---------------------------------------------------------------------------
// POST /api/version/upgrade
// ---------------------------------------------------------------------------

/// Requests the managed launcher to apply its staged update.
pub async fn trigger_upgrade(State(_state): State<AppState>) -> Result<Json<serde_json::Value>> {
    crate::update_maintenance::request_managed_action("apply-request").await?;
    Ok(Json(json!({ "status": "queued" })))
}

// ---------------------------------------------------------------------------
// POST /api/version/restart
// ---------------------------------------------------------------------------

/// Requests a restart from the managed launcher.
pub async fn trigger_restart(State(_state): State<AppState>) -> Result<Json<serde_json::Value>> {
    crate::update_maintenance::request_managed_action("restart-request").await?;
    Ok(Json(json!({ "status": "queued" })))
}

// ---------------------------------------------------------------------------
// POST /api/version/skip
// ---------------------------------------------------------------------------

/// Request body for the skip endpoint.
#[derive(Debug, Deserialize)]
pub struct SkipVersionRequest {
    pub version: String,
}

pub async fn prepare_handler(
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>> {
    let readiness = crate::update_maintenance::prepare_update(&state).await?;
    Ok(Json(json!(readiness)))
}

pub async fn cancel_handler(
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>> {
    crate::update_maintenance::cancel_update(&state).await?;
    Ok(Json(json!({ "status": "cancelled" })))
}

/// Mark a version as skipped so it no longer surfaces in update notifications.
///
/// Persists the skipped version to `~/.rushdino/skipped_versions.json`.
/// Returns `{ status: "skipped", version }`.
pub async fn skip_version(
    _state: State<AppState>,
    Json(body): Json<SkipVersionRequest>,
) -> Result<Json<serde_json::Value>> {
    let home = init::default_home_dir();
    add_skipped_version(&home, &body.version)?;
    Ok(Json(
        json!({ "status": "skipped", "version": body.version }),
    ))
}
