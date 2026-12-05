use std::{
    path::{Path, PathBuf},
    time::Duration,
};

#[cfg(test)]
pub(super) use rushdino_common::updates::install_location_supported;
pub(super) use rushdino_common::updates::{
    self, install_layout_supported, persist_staged, staged_update, write_json_atomic,
};
use rushdino_common::Result;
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

pub(super) fn automatic_candidate_allowed(home: &Path) -> bool {
    if updates::read_settings(home)
        .ok()
        .and_then(|settings| settings.held_version)
        .is_some()
    {
        return false;
    }
    staged_update(home).is_some_and(|staged| {
        !updates::load_skipped_versions(home).contains(&staged.version)
    })
}

pub(super) fn update_failed(home: &Path) -> bool {
    home.join("updates/failure.json").exists() || home.join("updates/installing.json").exists()
}

pub(super) fn record_failure(home: &Path, version: &str, message: &str) -> Result<()> {
    write_json_atomic(
        &home.join("updates/failure.json"),
        &json!({"version":version,"message":message,"at":chrono::Utc::now().to_rfc3339()}),
    )
}
