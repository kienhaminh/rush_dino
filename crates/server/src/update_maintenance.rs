//! Admission control for managed service updates.

use std::time::Duration;

use axum::Json;
use serde::Serialize;
use serde_json::json;

use crate::state::AppState;

static PREPARE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const MAINTENANCE_LEASE: Duration = Duration::from_secs(60);

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateReadiness {
    pub ready: bool,
    pub busy: Vec<String>,
    pub lease_seconds: u64,
}

async fn active_work_connection(
    connection: &mut sqlx::SqliteConnection,
) -> rushdino_common::Result<Vec<String>> {
    let mut busy = Vec::new();
    for (label, query) in [
        ("task", "SELECT EXISTS(SELECT 1 FROM tasks WHERE state IN ('planning','running','cancelling'))"),
        ("task_planner", "SELECT EXISTS(SELECT 1 FROM task_planner_calls WHERE state='planning')"),
        (
            "agent_run",
            "SELECT EXISTS(SELECT 1 FROM runtime_runs WHERE state NOT IN ('completed', 'failed', 'aborted'))",
        ),
        (
            "agent_work",
            "SELECT EXISTS(SELECT 1 FROM works WHERE state IN ('queued', 'executing', 'cancelling', 'unknown'))",
        ),
        (
            "workflow_attempt",
            "SELECT EXISTS(SELECT 1 FROM workflow_attempts WHERE status IN ('running', 'unknown'))",
        ),
        (
            "process_execution",
            "SELECT EXISTS(SELECT 1 FROM command_executions WHERE state IN ('queued', 'running', 'cancel_requested', 'unknown'))",
        ),
        (
            "cron_run",
            "SELECT EXISTS(SELECT 1 FROM cron_job_runs WHERE status = 'running')",
        ),
        (
            "dream_run",
            "SELECT EXISTS(SELECT 1 FROM dream_runs WHERE status = 'running')",
        ),
    ] {
        if sqlx::query_scalar::<_, bool>(query).fetch_one(&mut *connection).await? {
            busy.push(label.to_owned());
        }
    }
    Ok(busy)
}

#[cfg(test)]
async fn active_work(pool: &sqlx::SqlitePool) -> rushdino_common::Result<Vec<String>> {
    active_work_connection(&mut *pool.acquire().await?).await
}

fn managed_service() -> bool {
    std::env::var("RUSHDINO_MANAGED_SERVICE").is_ok_and(|value| value == "1")
}

/// Closes new work admission and reports whether meaningful work has drained.
pub async fn prepare_update(state: &AppState) -> rushdino_common::Result<UpdateReadiness> {
    if !managed_service() {
        return Err(rushdino_common::AppError::Validation(
            "update maintenance requires the managed service".to_owned(),
        ));
    }

    let _prepare = PREPARE.lock().await;
    let kill_switch = &state.orchestration.safety.kill_switch;
    let pool = state.pool();
    // Serialize the idle snapshot with durable admission before closing in-memory starts.
    // Busy work never sees a temporary maintenance refusal for its next tool call.
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let busy = active_work_connection(&mut tx).await?;
    if !busy.is_empty() {
        tx.rollback().await?;
        return Ok(UpdateReadiness {
            ready: false,
            busy,
            lease_seconds: 0,
        });
    }
    let generation = kill_switch.begin_maintenance().await;
    if let Err(error) = sqlx::query("INSERT INTO update_maintenance (singleton,generation,expires_at) VALUES (1,?,unixepoch()+60) ON CONFLICT(singleton) DO UPDATE SET generation=excluded.generation,expires_at=excluded.expires_at")
        .bind(generation as i64).execute(&mut *tx).await {
        kill_switch.release_maintenance(generation).await;
        return Err(error.into());
    }
    if let Err(error) = tx.commit().await {
        kill_switch.release_maintenance(generation).await;
        return Err(error.into());
    }

    let kill_switch = kill_switch.clone();
    tokio::spawn(async move {
        tokio::time::sleep(MAINTENANCE_LEASE).await;
        let _prepare = PREPARE.lock().await;
        clear_lease(pool.as_ref(), generation).await;
        kill_switch.release_maintenance(generation).await;
    });

    Ok(UpdateReadiness {
        ready: true,
        busy,
        lease_seconds: MAINTENANCE_LEASE.as_secs(),
    })
}

pub async fn cancel_update(state: &AppState) -> rushdino_common::Result<()> {
    if !managed_service() {
        return Err(rushdino_common::AppError::Validation(
            "update maintenance requires the managed service".to_owned(),
        ));
    }
    let _prepare = PREPARE.lock().await;
    sqlx::query("DELETE FROM update_maintenance")
        .execute(state.pool().as_ref())
        .await?;
    state
        .orchestration
        .safety
        .kill_switch
        .set_maintenance(false)
        .await;
    Ok(())
}

async fn clear_lease(pool: &sqlx::SqlitePool, generation: u64) {
    if let Err(error) = sqlx::query("DELETE FROM update_maintenance WHERE generation=?")
        .bind(generation as i64)
        .execute(pool)
        .await
    {
        tracing::warn!(%error, "update lease will expire instead of releasing immediately");
    }
}

/// Writes a marker that the managed launcher consumes.
pub async fn request_managed_action(marker: &str) -> rushdino_common::Result<()> {
    if !managed_service() {
        return Err(rushdino_common::AppError::Validation(
            "service control requires the managed service".to_owned(),
        ));
    }
    if marker == "apply-request"
        && !std::env::var("RUSHDINO_UPDATES_INSTALLABLE").is_ok_and(|value| value == "1")
    {
        return Err(rushdino_common::AppError::Validation("automatic installation is unavailable for this executable layout; install a release in ~/.local/bin or /usr/local/bin".into()));
    }
    let updates = rushdino_common::updates::directory(&rushdino_common::init::default_home_dir())?;
    tokio::fs::write(updates.join(marker), b"requested\n").await?;
    Ok(())
}

pub fn maintenance(state: &AppState) -> bool {
    state.orchestration.safety.kill_switch.maintenance()
}

pub async fn prepare_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
) -> rushdino_common::Result<Json<serde_json::Value>> {
    let readiness = prepare_update(&state).await?;
    Ok(Json(json!(readiness)))
}

pub async fn cancel_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
) -> rushdino_common::Result<Json<serde_json::Value>> {
    cancel_update(&state).await?;
    Ok(Json(json!({"status":"cancelled"})))
}

#[cfg(test)]
#[path = "update_maintenance_tests.rs"]
mod tests;
