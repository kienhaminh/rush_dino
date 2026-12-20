//! Admission control and operator update controls for managed service updates.

use std::path::Path;
use std::time::Duration;

use rushdino_common::updates::{
    self, current_version, CheckReceipt, UpdateMode, UpdateStatusSnapshot,
};
use rushdino_common::AppError;
use serde::Serialize;

use crate::state::AppState;

mod hosted;
pub(crate) use hosted::{deploy, HostedDeployment};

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

/// Read-only idle check used before expensive update preflight work; acquires no lease.
pub async fn check_readiness(state: &AppState) -> rushdino_common::Result<UpdateReadiness> {
    if !managed_service() {
        return Err(rushdino_common::AppError::Validation(
            "update maintenance requires the managed service".to_owned(),
        ));
    }
    readiness_snapshot(state).await
}

async fn readiness_snapshot(state: &AppState) -> rushdino_common::Result<UpdateReadiness> {
    readiness_snapshot_with(&state.pool(), state.runtime.background_processes()).await
}

async fn readiness_snapshot_with(
    pool: &sqlx::SqlitePool,
    background_processes: &rushdino_agent::background_processes::BackgroundProcesses,
) -> rushdino_common::Result<UpdateReadiness> {
    let mut connection = pool.acquire().await?;
    let mut busy = active_work_connection(&mut connection).await?;
    if background_processes.has_running() {
        busy.push("background_process".to_owned());
    }
    Ok(UpdateReadiness {
        ready: busy.is_empty(),
        busy,
        lease_seconds: 0,
    })
}

/// Closes new work admission and reports whether meaningful work has drained.
pub async fn prepare_update(state: &AppState) -> rushdino_common::Result<UpdateReadiness> {
    if !managed_service() {
        return Err(rushdino_common::AppError::Validation(
            "update maintenance requires the managed service".to_owned(),
        ));
    }

    acquire_lease(state, MAINTENANCE_LEASE).await
}

async fn acquire_lease(
    state: &AppState,
    lease: Duration,
) -> rushdino_common::Result<UpdateReadiness> {
    let _prepare = PREPARE.lock().await;
    let admission = &state.runtime.safety().maintenance;
    let pool = state.pool();
    // Serialize the idle snapshot with durable admission before closing in-memory starts.
    // Busy work never sees a temporary maintenance refusal for its next tool call.
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let mut busy = active_work_connection(&mut tx).await?;
    if state.runtime.background_processes().has_running() {
        busy.push("background_process".to_owned());
    }
    if !busy.is_empty() {
        tx.rollback().await?;
        return Ok(UpdateReadiness {
            ready: false,
            busy,
            lease_seconds: 0,
        });
    }
    let generation = admission.begin_maintenance().await;
    if let Err(error) = sqlx::query("INSERT INTO update_maintenance (singleton,generation,expires_at) VALUES (1,?,unixepoch()+?) ON CONFLICT(singleton) DO UPDATE SET generation=excluded.generation,expires_at=excluded.expires_at")
        .bind(generation as i64).bind(lease.as_secs() as i64).execute(&mut *tx).await {
        admission.release_maintenance(generation).await;
        return Err(error.into());
    }
    if let Err(error) = tx.commit().await {
        admission.release_maintenance(generation).await;
        return Err(error.into());
    }

    let admission = admission.clone();
    state
        .workers
        .spawn_cancellable(move |cancel| async move {
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = tokio::time::sleep(lease) => {}
            }
            let _prepare = PREPARE.lock().await;
            clear_lease(pool.as_ref(), generation).await;
            admission.release_maintenance(generation).await;
        })
        .await;

    Ok(UpdateReadiness {
        ready: true,
        busy,
        lease_seconds: lease.as_secs(),
    })
}

pub async fn cancel_update(state: &AppState) -> rushdino_common::Result<()> {
    if !managed_service() {
        return Err(rushdino_common::AppError::Validation(
            "update maintenance requires the managed service".to_owned(),
        ));
    }
    release_lease(state).await
}

async fn release_lease(state: &AppState) -> rushdino_common::Result<()> {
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

fn install_supported() -> bool {
    if managed_service() {
        std::env::var("RUSHDINO_UPDATES_INSTALLABLE").is_ok_and(|value| value == "1")
    } else {
        std::env::current_exe()
            .ok()
            .is_some_and(|exe| updates::install_layout_supported(&exe))
    }
}

pub fn update_status_at(
    home: &Path,
    install_supported: bool,
    managed_service: bool,
) -> rushdino_common::Result<UpdateStatusSnapshot> {
    updates::read_status_snapshot(home, install_supported, managed_service)
}

pub fn update_status(state: &AppState) -> rushdino_common::Result<UpdateStatusSnapshot> {
    let mut status = update_status_at(
        &rushdino_common::init::default_home_dir(),
        install_supported(),
        managed_service(),
    )?;
    if let Some(host) = &state.hosted_update {
        status.hosted_update = Some(host.status(state));
    }
    Ok(status)
}

pub fn set_update_mode_at(
    home: &Path,
    mode: UpdateMode,
    install_supported: bool,
    managed_service: bool,
) -> rushdino_common::Result<UpdateStatusSnapshot> {
    let mut settings = updates::read_settings(home)?;
    settings.mode = Some(mode);
    updates::write_settings(home, &settings)?;
    update_status_at(home, install_supported, managed_service)
}

pub fn set_update_mode(mode: UpdateMode) -> rushdino_common::Result<UpdateStatusSnapshot> {
    set_update_mode_at(
        &rushdino_common::init::default_home_dir(),
        mode,
        install_supported(),
        managed_service(),
    )
}

pub async fn check_for_updates(state: &AppState) -> rushdino_common::Result<UpdateStatusSnapshot> {
    if state.hosted_update.is_some() {
        // A hosted image is selected by the deployer, never by the CLI release feed.
        return update_status(state);
    }
    let _guard = state
        .update_check_lock
        .try_lock()
        .map_err(|_| AppError::Conflict("an update check is already running".to_owned()))?;
    let home = rushdino_common::init::default_home_dir();
    let active = current_version();
    let result = updates::stage_latest_for(&home, active).await;
    updates::directory(&home)?;
    updates::write_json_atomic(
        &home.join("updates/check.json"),
        &CheckReceipt {
            at: chrono::Utc::now().to_rfc3339(),
            error: result.as_ref().err().map(ToString::to_string),
        },
    )?;
    if let Some(staged) = result? {
        updates::persist_staged(&home, &staged)?;
    }
    update_status(state)
}

pub async fn retry_update_at(
    home: &Path,
    install_supported: bool,
    managed_service: bool,
) -> rushdino_common::Result<UpdateStatusSnapshot> {
    let updates = updates::directory(home)?;
    if updates.join("installing.json").exists() {
        return Err(AppError::Conflict(
            "an interrupted update needs CLI repair first (`rushdino updates repair`)".into(),
        ));
    }
    request_managed_apply_checks(install_supported, managed_service)?;
    match std::fs::remove_file(updates.join("failure.json")) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(err.into()),
    }
    tokio::fs::write(updates.join("apply-request"), b"requested\n").await?;
    update_status_at(home, install_supported, managed_service)
}

pub async fn retry_update() -> rushdino_common::Result<UpdateStatusSnapshot> {
    retry_update_at(
        &rushdino_common::init::default_home_dir(),
        install_supported(),
        managed_service(),
    )
    .await
}

fn request_managed_apply_checks(
    install_supported: bool,
    managed_service: bool,
) -> rushdino_common::Result<()> {
    if !managed_service {
        return Err(rushdino_common::AppError::Validation(
            "service control requires the managed service".to_owned(),
        ));
    }
    if !install_supported {
        return Err(rushdino_common::AppError::Validation(
            "automatic installation is unavailable for this executable layout; install a release in ~/.local/bin or /usr/local/bin".into(),
        ));
    }
    Ok(())
}

/// Writes a marker that the managed launcher consumes.
pub async fn request_managed_action(marker: &str) -> rushdino_common::Result<()> {
    if !managed_service() {
        return Err(rushdino_common::AppError::Validation(
            "service control requires the managed service".to_owned(),
        ));
    }
    if marker == "apply-request" && !install_supported() {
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

/// How long a stop waits for running work, in seconds (`RUSHDINO_SHUTDOWN_DRAIN_SECS`). A host
/// that restarts the server to update it, such as Railway (SIGTERM, then SIGKILL after its
/// draining time), sets it a little under that time. Unset or 0: the server stops at once, as
/// a desktop quitting its own server expects.
pub const SHUTDOWN_DRAIN_ENV: &str = "RUSHDINO_SHUTDOWN_DRAIN_SECS";
/// The longest drain the setting can ask for.
const MAX_SHUTDOWN_DRAIN: Duration = Duration::from_secs(60 * 60);

fn shutdown_drain() -> Duration {
    std::env::var(SHUTDOWN_DRAIN_ENV)
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .map_or(Duration::ZERO, Duration::from_secs)
        .min(MAX_SHUTDOWN_DRAIN)
}

/// Before the server stops: closes admission to new work and waits, for at most the configured
/// drain, until running turns, Dreaming runs and background processes finish. The listeners keep
/// answering meanwhile, so desktops see the server preparing for an update.
pub async fn drain_before_shutdown(state: &AppState) {
    drain_with(
        &state.pool(),
        state.runtime.background_processes(),
        &state.runtime.safety().maintenance,
        shutdown_drain(),
        Duration::from_secs(1),
    )
    .await;
}

/// The work still running when the drain ended (empty once it all finished).
async fn drain_with(
    pool: &sqlx::SqlitePool,
    background_processes: &rushdino_agent::background_processes::BackgroundProcesses,
    admission: &rushdino_agent::safety::MaintenanceAdmission,
    limit: Duration,
    poll: Duration,
) -> Vec<String> {
    if limit.is_zero() {
        return Vec::new();
    }
    // The process exits after this, so the admission never needs to reopen.
    admission.begin_maintenance().await;
    let deadline = tokio::time::Instant::now() + limit;
    let mut announced = false;
    loop {
        let busy = match readiness_snapshot_with(pool, background_processes).await {
            Ok(readiness) => readiness.busy,
            Err(error) => {
                tracing::warn!(%error, "could not check running work before stopping");
                return Vec::new();
            }
        };
        if busy.is_empty() {
            if announced {
                tracing::info!("running work finished; stopping");
            }
            return busy;
        }
        if tokio::time::Instant::now() >= deadline {
            tracing::warn!(?busy, "stopping with work still running after the drain");
            return busy;
        }
        if !announced {
            tracing::info!(
                ?busy,
                limit_secs = limit.as_secs(),
                "stop requested: waiting for running work before stopping"
            );
            announced = true;
        }
        tokio::time::sleep(poll).await;
    }
}

#[cfg(test)]
#[path = "update_maintenance_tests.rs"]
mod tests;
