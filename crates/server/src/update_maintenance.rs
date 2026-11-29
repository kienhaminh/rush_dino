//! Admission control for managed service updates.

use std::time::Duration;

use serde::Serialize;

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
        (
            "agent_run",
            "SELECT EXISTS(SELECT 1 FROM runtime_runs WHERE state NOT IN ('completed', 'failed', 'aborted'))",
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
    let admission = &state.runtime.safety().maintenance;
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
    let generation = admission.begin_maintenance().await;
    if let Err(error) = sqlx::query("INSERT INTO update_maintenance (singleton,generation,expires_at) VALUES (1,?,unixepoch()+60) ON CONFLICT(singleton) DO UPDATE SET generation=excluded.generation,expires_at=excluded.expires_at")
        .bind(generation as i64).execute(&mut *tx).await {
        admission.release_maintenance(generation).await;
        return Err(error.into());
    }
    if let Err(error) = tx.commit().await {
        admission.release_maintenance(generation).await;
        return Err(error.into());
    }

    let admission = admission.clone();
    tokio::spawn(async move {
        tokio::time::sleep(MAINTENANCE_LEASE).await;
        let _prepare = PREPARE.lock().await;
        clear_lease(pool.as_ref(), generation).await;
        admission.release_maintenance(generation).await;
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
        .runtime
        .safety()
        .maintenance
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
    if marker == "apply-request" {
        refuse_after_failed_update(&updates)?;
    }
    tokio::fs::write(updates.join(marker), b"requested\n").await?;
    Ok(())
}

/// The launcher does not apply while a failed or interrupted update is recorded; say so instead
/// of queueing a request it will ignore.
fn refuse_after_failed_update(updates: &std::path::Path) -> rushdino_common::Result<()> {
    if updates.join("installing.json").exists() {
        return Err(rushdino_common::AppError::Validation(
            "an interrupted update needs repair first; inspect `rushdino updates status`".into(),
        ));
    }
    if let Ok(bytes) = std::fs::read(updates.join("failure.json")) {
        let failure: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
        return Err(rushdino_common::AppError::Validation(format!(
            "version {} failed to update ({}); correct it, then run `rushdino updates retry`",
            failure["version"].as_str().unwrap_or("unknown"),
            failure["message"].as_str().unwrap_or("no message recorded"),
        )));
    }
    Ok(())
}

pub fn maintenance(state: &AppState) -> bool {
    state.runtime.safety().maintenance.maintenance()
}

#[cfg(test)]
#[path = "update_maintenance_tests.rs"]
mod tests;
