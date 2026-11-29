use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use rushdino_common::{
    updates::{self, StagedUpdate},
    AppError, Result,
};
use serde::Serialize;
use serde_json::json;

pub(super) async fn request_apply() -> Result<()> {
    let response = crate::api_client::ApiClient::try_new()?
        .post("/api/version/upgrade", json!({}))
        .await?;
    println!("{}", response);
    Ok(())
}

pub(super) fn jitter(interval: Duration) -> Duration {
    let bound = (interval.as_secs() / 10).max(1);
    let delta = rand::random::<u64>() % (bound * 2 + 1);
    Duration::from_secs(
        interval
            .as_secs()
            .saturating_sub(bound)
            .saturating_add(delta),
    )
}

pub(super) fn install_layout_supported(exe: &Path) -> bool {
    !cfg!(debug_assertions) && install_location_supported(exe, dirs::home_dir().as_deref())
}

pub(super) fn install_location_supported(exe: &Path, home: Option<&Path>) -> bool {
    if exe.file_name().is_none_or(|name| name != "rushdino") {
        return false;
    }
    let Some(parent) = exe.parent() else {
        return false;
    };
    parent == Path::new("/usr/local/bin")
        || home.is_some_and(|home| parent == home.join(".local/bin"))
}

pub(super) async fn maybe_stage(home: &Path, should_check: bool) -> Result<()> {
    if !should_check
        || (staged_update(home).is_some()
            && !update_failed(home)
            && automatic_candidate_allowed(home))
    {
        return Ok(());
    }
    let active = active_version()
        .await
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").into());
    let result = updates::stage_latest_for(home, &active).await;
    write_json_atomic(
        &home.join("updates/check.json"),
        &json!({"at":chrono::Utc::now().to_rfc3339(),"error":result.as_ref().err().map(ToString::to_string)}),
    )?;
    if let Some(staged) = result? {
        let failed_version = std::fs::read(home.join("updates/failure.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .and_then(|value| value["version"].as_str().map(str::to_owned));
        if failed_version
            .as_deref()
            .is_some_and(|failed| !version_at_least(failed, &staged.version))
        {
            let _ = std::fs::remove_file(home.join("updates/failure.json"));
        }
        if active_version()
            .await
            .is_some_and(|active| version_at_least(&active, &staged.version))
        {
            let _ = std::fs::remove_file(home.join("updates/staged.json"));
            return Ok(());
        }
        persist_staged(home, &staged)?;
        tracing::info!(version=%staged.version, "update staged");
    }
    Ok(())
}

pub(super) async fn active_version() -> Option<String> {
    let client = crate::api_client::ApiClient::try_new().ok()?;
    tokio::time::timeout(Duration::from_secs(2), client.get("/healthz"))
        .await
        .ok()?
        .ok()?
        .get("version")?
        .as_str()
        .map(str::to_owned)
}

pub(super) fn version_at_least(active: &str, candidate: &str) -> bool {
    match (
        semver::Version::parse(active.trim_start_matches('v')),
        semver::Version::parse(candidate.trim_start_matches('v')),
    ) {
        (Ok(active), Ok(candidate)) => active >= candidate,
        _ => false,
    }
}

pub(super) fn binary_path() -> Result<PathBuf> {
    static PATH: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    if let Some(path) = PATH.get() {
        return Ok(path.clone());
    }
    let path = std::env::current_exe()?.canonicalize()?;
    let _ = PATH.set(path.clone());
    Ok(path)
}

pub(super) fn persist_staged(home: &Path, staged: &StagedUpdate) -> Result<()> {
    updates::directory(home)?;
    let path = home.join("updates/staged.json");
    let temp = home.join(format!(
        "updates/.staged-{:032x}.tmp",
        rand::random::<u128>()
    ));
    std::fs::write(
        &temp,
        serde_json::to_vec(staged).map_err(|e| AppError::Agent(e.to_string()))?,
    )?;
    std::fs::rename(temp, path)?;
    Ok(())
}

/// The recorded staged update, accepted only when it names the launcher's own staged file for
/// its version. A record pointing anywhere else is ignored rather than executed.
pub(super) fn staged_update(home: &Path) -> Option<StagedUpdate> {
    let bytes = std::fs::read(home.join("updates/staged.json")).ok()?;
    let staged: StagedUpdate = serde_json::from_slice(&bytes).ok()?;
    let version = semver::Version::parse(&staged.version).ok()?;
    if staged.path != updates::staged_binary_path(home, &version.to_string()) {
        tracing::warn!(path = %staged.path.display(), "ignoring a staged update outside the launcher's staging location");
        return None;
    }
    std::fs::symlink_metadata(&staged.path)
        .is_ok_and(|metadata| metadata.file_type().is_file())
        .then_some(staged)
}

pub(super) fn automatic_candidate_allowed(home: &Path) -> bool {
    staged_update(home).is_some_and(|staged| {
        !rushdino_common::release_check::load_skipped_versions(home).contains(&staged.version)
    })
}

pub(super) fn update_failed(home: &Path) -> bool {
    home.join("updates/failure.json").exists() || home.join("updates/installing.json").exists()
}

pub(super) fn write_json_atomic(path: &Path, value: &impl Serialize) -> Result<()> {
    let temporary = path.with_extension(format!("{:032x}.tmp", rand::random::<u128>()));
    let bytes = serde_json::to_vec(value).map_err(|e| AppError::Agent(e.to_string()))?;
    let mut file = std::fs::File::create(&temporary)?;
    std::io::Write::write_all(&mut file, &bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&temporary, path)?;
    Ok(())
}

pub(super) fn record_failure(home: &Path, version: &str, message: &str) -> Result<()> {
    write_json_atomic(
        &home.join("updates/failure.json"),
        &json!({"version":version,"message":message,"at":chrono::Utc::now().to_rfc3339()}),
    )
}
