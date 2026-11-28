use std::path::{Path, PathBuf};
#[cfg(test)]
use std::time::Duration;

use clap::{Subcommand, ValueEnum};
#[cfg(test)]
use rushdino_common::updates::StagedUpdate;
use rushdino_common::{init, updates, AppError, Result};
use serde::{Deserialize, Serialize};

mod release;
mod staging;
mod watchdog;

#[cfg(test)]
use tokio::{process::Command, time::sleep};

#[cfg(test)]
use release::{install_location_supported, staged_update, update_failed, version_at_least};
#[cfg(test)]
use staging::{
    install_and_restart_at, prepare_install, replace_from, restore_install, InstallBackup,
};
#[cfg(test)]
use watchdog::{
    probe_health, run_managed_at, spawn_server_at, stop_child, terminate_child, WatchdogPolicy,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum UpdateMode {
    Off,
    Download,
    Auto,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Settings {
    mode: Option<UpdateMode>,
}

#[derive(Debug, Subcommand)]
pub enum UpdateAction {
    Status,
    Mode {
        mode: UpdateMode,
    },
    Check,
    Apply,
    /// Retry a failed version after correcting its reported problem
    Retry,
    #[command(hide = true)]
    ValidateServer,
    #[command(hide = true)]
    Probe {
        #[arg(long)]
        database: PathBuf,
    },
}

pub async fn execute(action: UpdateAction) -> Result<()> {
    let home = init::default_home_dir();
    match action {
        UpdateAction::ValidateServer => return watchdog::validate_server().await,
        UpdateAction::Status => {
            let settings = read_settings(&home)?;
            let staged = release::staged_update(&home);
            println!(
                "installation supported by this executable: {}",
                release::install_layout_supported(&release::binary_path()?)
            );
            println!(
                "mode: {}",
                settings
                    .mode
                    .map(|mode| mode.as_str())
                    .unwrap_or("auto (managed release installations only)")
            );
            for name in ["check.json", "last-update.json", "installing.json"] {
                if let Ok(contents) = std::fs::read_to_string(home.join("updates").join(name)) {
                    println!("{name}: {}", contents.trim());
                }
            }
            if let Some(update) = staged {
                println!("staged: {} ({})", update.version, update.path.display());
            }
            if let Ok(failure) = std::fs::read_to_string(home.join("updates/failure.json")) {
                println!("last failure: {}", failure.trim());
            }
        }
        UpdateAction::Mode { mode } => {
            write_settings(&home, Settings { mode: Some(mode) })?;
            println!("Update mode set to {}", mode.as_str());
        }
        UpdateAction::Check => match updates::stage_latest(&home).await? {
            Some(update) => {
                release::persist_staged(&home, &update)?;
                println!("Staged version {}", update.version)
            }
            None => println!("No newer stable release is available"),
        },
        UpdateAction::Retry => {
            if home.join("updates/installing.json").exists() {
                return Err(AppError::Validation(
                    "an interrupted installation needs repair before retrying".into(),
                ));
            }
            let _ = std::fs::remove_file(home.join("updates/failure.json"));
            release::request_apply().await?;
        }
        UpdateAction::Apply => {
            release::request_apply().await?;
        }
        UpdateAction::Probe { database } => {
            let _config = rushdino_common::AppConfig::load()?;
            let pool = rushdino_common::db::open_and_migrate(&database).await?;
            let result: String = sqlx::query_scalar("PRAGMA quick_check")
                .fetch_one(&pool)
                .await
                .map_err(|e| AppError::Agent(format!("database preflight failed: {e}")))?;
            pool.close().await;
            if result != "ok" {
                return Err(AppError::Validation(format!(
                    "database preflight failed: {result}"
                )));
            }
        }
    }
    Ok(())
}

impl UpdateMode {
    fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Download => "download",
            Self::Auto => "auto",
        }
    }
}

/// Entry point of the installed native service; it keeps the server running and applies updates.
pub async fn run_managed() -> Result<()> {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .try_init();
    let home = init::default_home_dir();
    updates::directory(&home)?;
    let _lock = acquire_lock(&home)?;
    if home.join("updates/installing.json").exists() {
        tracing::error!("unfinished update: service paused for repair; inspect rushdino updates status and retained backups");
        shutdown_signal().await;
        return Ok(());
    }
    watchdog::run_managed_at(
        &home,
        &release::binary_path()?,
        || Ok(watchdog::health_url(&rushdino_common::AppConfig::load()?)),
        watchdog::WatchdogPolicy::default(),
        shutdown_signal(),
    )
    .await
}

async fn shutdown_signal() {
    #[cfg(unix)]
    if let Ok(mut signal) =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
    {
        tokio::select! { _=signal.recv()=>{}, _=tokio::signal::ctrl_c()=>{} }
        return;
    }
    let _ = tokio::signal::ctrl_c().await;
}

async fn await_or_cancel<F: std::future::Future>(
    future: F,
    shutdown: impl std::future::Future<Output = ()>,
) -> Option<F::Output> {
    tokio::select! { biased; _=shutdown=>None, result=future=>Some(result) }
}

async fn sleep_until(instant: tokio::time::Instant) {
    tokio::time::sleep_until(instant).await;
}

fn settings_path(home: &Path) -> PathBuf {
    home.join("updates/settings.json")
}

fn read_settings(home: &Path) -> Result<Settings> {
    let path = settings_path(home);
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|e| AppError::Validation(format!("invalid update settings: {e}"))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
        Err(e) => Err(e.into()),
    }
}

fn write_settings(home: &Path, settings: Settings) -> Result<()> {
    updates::directory(home)?;
    let bytes = serde_json::to_vec_pretty(&settings).map_err(|e| AppError::Agent(e.to_string()))?;
    let path = settings_path(home);
    let tmp = path.with_extension(format!("{:032x}.tmp", rand::random::<u128>()));
    std::fs::write(&tmp, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    }
    std::fs::rename(tmp, path)?;
    Ok(())
}

fn acquire_lock(home: &Path) -> Result<std::fs::File> {
    updates::directory(home)?;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(home.join("updates/manager.lock"))?;
    file.try_lock().map_err(|error| {
        AppError::Validation(format!("cannot acquire managed launcher lock: {error}"))
    })?;
    Ok(file)
}

#[cfg(test)]
#[path = "updater_tests.rs"]
mod tests;
