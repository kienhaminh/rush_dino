use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use rushdino_common::{
    init,
    updates::{self, StagedUpdate},
    AppError, Result,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::process::{Child, Command};

use super::{
    read_settings,
    release::{
        active_version, binary_path, record_failure, staged_update, version_at_least,
        write_json_atomic,
    },
    watchdog::{spawn_server_at, spawn_validation_at, stop_child, wait_for_health},
    UpdateMode,
};

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct InstallBackup {
    pub(super) executable: PathBuf,
    pub(super) binary_backup: PathBuf,
    pub(super) database: PathBuf,
    pub(super) database_backup: PathBuf,
    pub(super) phase: String,
    pub(super) version: String,
}

pub(super) async fn apply_staged(home: &Path, child: &mut Child, explicit: bool) -> Result<()> {
    if !explicit
        && read_settings(home)?
            .mode
            .is_some_and(|mode| mode != UpdateMode::Auto)
    {
        return Ok(());
    }
    let Some(staged) = staged_update(home) else {
        return Ok(());
    };
    if active_version()
        .await
        .is_some_and(|active| version_at_least(&active, &staged.version))
    {
        let _ = tokio::fs::remove_file(home.join("updates/staged.json")).await;
        let _ = tokio::fs::remove_file(home.join("updates/apply-request")).await;
        return Ok(());
    }
    updates::verify_staged(&staged)?;
    let backup_db = snapshot_database(home).await?;
    let probed = probe_candidate(&staged, &backup_db).await;
    // The preflight copy holds the whole database; it is needed only while the probe runs.
    remove_database_files(&backup_db);
    if !probed? {
        record_failure(
            home,
            &staged.version,
            "candidate failed configuration/database preflight",
        )?;
        return Err(AppError::Validation(
            "candidate failed its configuration and database preflight".into(),
        ));
    }
    let client = crate::api_client::ApiClient::try_new()?;
    let prepared = tokio::time::timeout(
        Duration::from_secs(10),
        client.post("/api/version/prepare", json!({})),
    )
    .await
    .map_err(|_| AppError::Agent("update prepare timed out".into()))??;
    if prepared.get("ready").and_then(|v| v.as_bool()) != Some(true) {
        return Ok(());
    }
    if let Err(error) = stop_child(child).await {
        let _ = client.post("/api/version/cancel", json!({})).await;
        return Err(error);
    }
    let result = install_and_restart(home, &staged, child).await;
    // A failure before the journal exists leaves nothing to repair: bring the old server back
    // instead of leaving the service without a backend.
    if result.is_err()
        && !home.join("updates/installing.json").exists()
        && !matches!(child.try_wait(), Ok(None))
    {
        *child = spawn_server_at(&binary_path()?, home)?;
    }
    result
}

fn remove_database_files(path: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let mut file = path.as_os_str().to_os_string();
        file.push(suffix);
        let _ = std::fs::remove_file(PathBuf::from(file));
    }
}

async fn snapshot_database(home: &Path) -> Result<PathBuf> {
    snapshot_database_at(
        &home.join("updates/preflight.db"),
        &rushdino_common::AppConfig::load()?.db_path,
    )
    .await
}

async fn snapshot_database_at(path: &Path, database: &Path) -> Result<PathBuf> {
    use sqlx::Connection;
    for suffix in ["", "-wal", "-shm"] {
        let mut file = path.as_os_str().to_os_string();
        file.push(suffix);
        match std::fs::remove_file(PathBuf::from(file)) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    let options = sqlx::sqlite::SqliteConnectOptions::new().filename(database);
    let mut connection = sqlx::SqliteConnection::connect_with(&options)
        .await
        .map_err(|e| AppError::Agent(format!("cannot open database for update preflight: {e}")))?;
    sqlx::query("VACUUM INTO ?")
        .bind(path.to_string_lossy().as_ref())
        .execute(&mut connection)
        .await
        .map_err(|e| {
            AppError::Agent(format!(
                "cannot snapshot database for update preflight: {e}"
            ))
        })?;
    connection
        .close()
        .await
        .map_err(|e| AppError::Agent(e.to_string()))?;
    Ok(path.to_path_buf())
}

async fn probe_candidate(staged: &StagedUpdate, database: &Path) -> Result<bool> {
    let output = tokio::time::timeout(
        Duration::from_secs(30),
        Command::new(&staged.path)
            .args(["updates", "probe", "--database"])
            .arg(database)
            .env("RUSHDINO_HOME", init::default_home_dir())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| AppError::Agent("update preflight exceeded 30 seconds".into()))?
    .map_err(|e| AppError::Agent(format!("cannot run update preflight: {e}")))?;
    Ok(output.status.success())
}

async fn install_and_restart(home: &Path, staged: &StagedUpdate, child: &mut Child) -> Result<()> {
    install_and_restart_at(
        home,
        staged,
        child,
        &binary_path()?,
        &rushdino_common::AppConfig::load()?,
    )
    .await
}

pub(super) async fn install_and_restart_at(
    home: &Path,
    staged: &StagedUpdate,
    child: &mut Child,
    executable: &Path,
    config: &rushdino_common::AppConfig,
) -> Result<()> {
    // This snapshot is taken after the old child exits; the preflight snapshot may be stale.
    let database_backup =
        snapshot_database_at(&home.join("updates/rollback.db"), &config.db_path).await?;
    let backup = InstallBackup {
        binary_backup: home.join("updates/rushdino-previous"),
        executable: executable.to_path_buf(),
        database: config.db_path.clone(),
        database_backup,
        phase: "validating".into(),
        version: staged.version.clone(),
    };
    let result = prepare_install(home, staged, &backup);
    if let Err(error) = result {
        *child = spawn_server_at(executable, home)?;
        return Err(error);
    }
    let validation = async {
        replace_from(&staged.path, &backup.executable)?;
        *child = spawn_validation_at(executable, home)?;
        if !wait_for_health(staged, Duration::from_secs(45), true, config, child).await {
            return Err(AppError::Agent(
                "candidate failed validation health check".into(),
            ));
        }
        stop_child(child).await?;
        Ok::<(), AppError>(())
    }
    .await;
    if let Err(error) = validation {
        // Restore only before activation: the validation child never starts workers or accepts work.
        stop_child(child).await?;
        restore_install(&backup)?;
        clear_database_lease(&backup.database).await?;
        record_failure(home, &staged.version, &error.to_string())?;
        std::fs::remove_file(home.join("updates/installing.json"))?;
        *child = spawn_server_at(executable, home)?;
        return Err(error);
    }
    let mut backup = backup;
    backup.phase = "activating".into();
    write_json_atomic(&home.join("updates/installing.json"), &backup)?;
    clear_database_lease(&backup.database).await?;
    *child = spawn_server_at(executable, home)?;
    if !wait_for_health(staged, Duration::from_secs(45), false, config, child).await {
        record_failure(
            home,
            &staged.version,
            "activation health failed; database may have new work, automatic rollback refused",
        )?;
        return Err(AppError::Agent(
            "new server failed activation; retained database and binary backups for repair".into(),
        ));
    }
    for name in [
        "failure.json",
        "installing.json",
        "apply-request",
        "staged.json",
    ] {
        let _ = std::fs::remove_file(home.join("updates").join(name));
    }
    // The installed copy is the executable now; the rollback backups stay until the next update.
    let _ = std::fs::remove_file(&staged.path);
    write_json_atomic(
        &home.join("updates/last-update.json"),
        &json!({"version":staged.version,"status":"active","at":chrono::Utc::now().to_rfc3339()}),
    )?;
    Ok(())
}

pub(super) fn prepare_install(
    home: &Path,
    staged: &StagedUpdate,
    backup: &InstallBackup,
) -> Result<()> {
    updates::verify_staged(staged)?;
    std::fs::copy(&backup.executable, &backup.binary_backup)?;
    write_json_atomic(&home.join("updates/installing.json"), backup)
}

pub(super) fn replace_from(source: &Path, target: &Path) -> Result<()> {
    let tmp = target.with_extension(format!("update-{:032x}", rand::random::<u128>()));
    let result = (|| {
        std::fs::copy(source, &tmp)?;
        sync_existing_file(&tmp)?;
        std::fs::rename(&tmp, target)?;
        Ok::<(), std::io::Error>(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result.map_err(Into::into)
}

fn sync_existing_file(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    let file = std::fs::File::open(path)?;
    #[cfg(windows)]
    let file = std::fs::OpenOptions::new().write(true).open(path)?;
    file.sync_all()
}

pub(super) fn restore_install(backup: &InstallBackup) -> Result<()> {
    if backup.phase != "validating" {
        return Err(AppError::Validation(
            "automatic database rollback after activation is refused".into(),
        ));
    }
    replace_from(&backup.binary_backup, &backup.executable)?;
    for suffix in ["-wal", "-shm"] {
        let mut path = backup.database.as_os_str().to_os_string();
        path.push(suffix);
        match std::fs::remove_file(PathBuf::from(path)) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    replace_from(&backup.database_backup, &backup.database)
}

async fn clear_database_lease(path: &Path) -> Result<()> {
    use sqlx::Connection;
    let mut connection = sqlx::SqliteConnection::connect_with(
        &sqlx::sqlite::SqliteConnectOptions::new().filename(path),
    )
    .await?;
    sqlx::query("DELETE FROM update_maintenance")
        .execute(&mut connection)
        .await?;
    connection.close().await?;
    Ok(())
}
