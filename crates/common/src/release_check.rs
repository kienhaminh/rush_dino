//! Shared release-checking, version-caching, and platform target helpers.
use std::cmp::Ordering;
use std::env::consts::{ARCH, OS};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use tokio::sync::Mutex;

use self_update::{backends::github::ReleaseList, update::Release};
use semver::Version;
use serde::Serialize;

use crate::{AppError, Result};

const REPO_OWNER: &str = "kienhaminh";
const REPO_NAME: &str = "rush_dino";
const BIN_NAME: &str = "rushdino";

const CACHE_TTL: Duration = Duration::from_secs(3600);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ReleaseChannel {
    Stable,
    Beta,
    Pinned,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReleaseAction {
    Upgrade,
    Downgrade,
}

#[derive(Debug, Clone)]
pub struct ResolvedRelease {
    pub release: Release,
    pub tag: String,
    pub channel: ReleaseChannel,
}

#[derive(Debug, Clone, Serialize)]
pub struct VersionCheckResult {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub is_critical: bool,
    pub release_notes: Option<String>,
    pub release_url: String,
    pub skipped: bool,
}

struct CachedCheck {
    result: VersionCheckResult,
    fetched_at: Instant,
}

fn version_cache() -> &'static Mutex<Option<CachedCheck>> {
    static CACHE: OnceLock<Mutex<Option<CachedCheck>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

/// Returns cached version check (1h TTL) with `skipped` re-evaluated per call.
pub async fn cached_version_check(skipped_versions: &[String]) -> Result<VersionCheckResult> {
    let mut guard = version_cache().lock().await;

    if let Some(cached) = guard.as_ref() {
        if cached.fetched_at.elapsed() < CACHE_TTL {
            let mut result = cached.result.clone();
            result.skipped =
                !result.is_critical && skipped_versions.contains(&result.latest_version);
            return Ok(result);
        }
    }

    // `fetch_releases` uses reqwest's blocking client, so keep it off the async executor.
    let skipped = skipped_versions.to_vec();
    let result = tokio::task::spawn_blocking(move || check_for_update_inner(&skipped))
        .await
        .map_err(|e| AppError::Agent(format!("spawn_blocking join error: {e}")))??;

    *guard = Some(CachedCheck {
        result: result.clone(),
        fetched_at: Instant::now(),
    });

    Ok(result)
}

fn check_for_update_inner(skipped_versions: &[String]) -> Result<VersionCheckResult> {
    let releases = fetch_releases()?;
    let current = current_version();

    let resolved = match resolve_latest_stable(&releases) {
        Ok(r) => r,
        Err(_) => {
            return Ok(VersionCheckResult {
                current_version: current.to_string(),
                latest_version: current.to_string(),
                has_update: false,
                is_critical: false,
                release_notes: None,
                release_url: format!("https://github.com/{REPO_OWNER}/{REPO_NAME}/releases"),
                skipped: false,
            });
        }
    };

    let latest_semver = parse_release_version(&resolved.tag)?;
    let current_semver = Version::parse(current)
        .map_err(|e| AppError::Validation(format!("invalid current version {current}: {e}")))?;
    let has_update = latest_semver > current_semver;
    let is_critical = resolved
        .release
        .body
        .as_deref()
        .map(is_critical_release)
        .unwrap_or(false);
    let latest_ver = resolved.release.version.clone();
    let skipped = !is_critical && skipped_versions.contains(&latest_ver);

    Ok(VersionCheckResult {
        current_version: current.to_string(),
        latest_version: latest_ver,
        has_update,
        is_critical,
        release_notes: resolved.release.body.clone(),
        release_url: format!(
            "https://github.com/{REPO_OWNER}/{REPO_NAME}/releases/tag/{}",
            resolved.tag
        ),
        skipped,
    })
}

pub fn resolve_latest_stable(releases: &[Release]) -> Result<ResolvedRelease> {
    let release = releases
        .iter()
        .filter(|r| parse_release_version(&tag_for_release(r)).is_ok_and(|v| v.pre.is_empty()))
        .filter(|r| has_exact_platform_asset(r))
        .max_by(|l, r| compare_releases(l, r))
        .cloned()
        .ok_or_else(|| {
            AppError::NotFound("no stable release found for this platform".to_string())
        })?;

    Ok(ResolvedRelease {
        tag: tag_for_release(&release),
        release,
        channel: ReleaseChannel::Stable,
    })
}

pub fn resolve_latest_beta(releases: &[Release]) -> Result<ResolvedRelease> {
    let release = releases
        .iter()
        .filter(|r| is_beta_tag(&tag_for_release(r)))
        .filter(|r| has_exact_platform_asset(r))
        .max_by(|l, r| compare_releases(l, r))
        .cloned()
        .ok_or_else(|| AppError::NotFound("no beta release found for this platform".to_string()))?;

    Ok(ResolvedRelease {
        tag: tag_for_release(&release),
        release,
        channel: ReleaseChannel::Beta,
    })
}

pub fn resolve_exact_release(releases: &[Release], version: &str) -> Result<ResolvedRelease> {
    let normalized = normalize_version_tag(version);
    let release = releases
        .iter()
        .find(|r| tag_for_release(r) == normalized)
        .cloned()
        .ok_or_else(|| AppError::NotFound(format!("release tag not found: {normalized}")))?;

    Ok(ResolvedRelease {
        tag: normalized,
        release,
        channel: ReleaseChannel::Pinned,
    })
}

pub fn normalize_version_tag(version: &str) -> String {
    if version.starts_with('v') {
        version.to_string()
    } else {
        format!("v{version}")
    }
}

pub fn parse_release_version(tag: &str) -> Result<Version> {
    let normalized = normalize_version_tag(tag);
    Version::parse(normalized.trim_start_matches('v'))
        .map_err(|e| AppError::Validation(format!("invalid release tag {normalized}: {e}")))
}

pub fn ensure_version_direction(
    current_version: &str,
    target_tag: &str,
    action: ReleaseAction,
) -> Result<()> {
    let target = parse_release_version(target_tag)?;
    let current = Version::parse(current_version).map_err(|e| {
        AppError::Validation(format!("invalid current version {current_version}: {e}"))
    })?;

    match action {
        ReleaseAction::Upgrade if target < current => Err(AppError::Validation(format!(
            "requested upgrade target {target_tag} is older than current version v{current_version}"
        ))),
        ReleaseAction::Downgrade if target >= current => Err(AppError::Validation(format!(
            "requested downgrade target {target_tag} must be older than current version v{current_version}"
        ))),
        _ => Ok(()),
    }
}

pub fn ensure_platform_asset(release: &Release, tag: &str) -> Result<()> {
    if !has_exact_platform_asset(release) {
        return Err(AppError::NotFound(format!(
            "release {tag} has no asset for {}",
            platform_asset_identifier()
        )));
    }
    Ok(())
}

pub fn is_critical_release(body: &str) -> bool {
    let lower = body.to_lowercase();
    lower.contains("[critical]") || lower.contains("[hotfix]")
}

use std::path::{Path, PathBuf};

pub fn skipped_versions_path(home: &Path) -> PathBuf {
    home.join("skipped_versions.json")
}

pub fn load_skipped_versions(home: &Path) -> Vec<String> {
    let path = skipped_versions_path(home);
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn add_skipped_version(home: &Path, version: &str) -> Result<()> {
    let mut skipped = load_skipped_versions(home);
    let normalized = version.trim_start_matches('v').to_string();
    if !skipped.contains(&normalized) {
        skipped.push(normalized);
    }
    let json = serde_json::to_string_pretty(&skipped)
        .map_err(|e| AppError::Agent(format!("failed to serialize skipped versions: {e}")))?;
    std::fs::write(skipped_versions_path(home), json)?;
    Ok(())
}

pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

pub fn platform_target() -> String {
    let arch_name = match ARCH {
        "x86_64" => "x86_64",
        "aarch64" | "arm64" => "aarch64",
        other => other,
    };
    format!("{OS}-{arch_name}")
}

pub fn platform_asset_identifier() -> String {
    format!(
        "{BIN_NAME}-{}{}",
        platform_target(),
        std::env::consts::EXE_SUFFIX
    )
}

pub fn repo_owner() -> &'static str {
    REPO_OWNER
}

pub fn repo_name() -> &'static str {
    REPO_NAME
}

pub fn bin_name() -> &'static str {
    if cfg!(windows) {
        "rushdino.exe"
    } else {
        BIN_NAME
    }
}

pub fn release_channel_label(channel: ReleaseChannel) -> &'static str {
    match channel {
        ReleaseChannel::Stable => "stable",
        ReleaseChannel::Beta => "beta",
        ReleaseChannel::Pinned => "pinned",
    }
}

pub fn fetch_releases() -> Result<Vec<Release>> {
    ReleaseList::configure()
        .repo_owner(repo_owner())
        .repo_name(repo_name())
        .build()
        .map_err(|e| AppError::Agent(format!("failed to configure release lookup: {e}")))?
        .fetch()
        .map_err(|e| AppError::Agent(format!("failed to fetch GitHub releases: {e}")))
}

fn is_beta_tag(tag: &str) -> bool {
    parse_release_version(tag)
        .map(|v| v.pre.as_str().starts_with("beta."))
        .unwrap_or(false)
}

fn tag_for_release(release: &Release) -> String {
    format!("v{}", release.version)
}

fn compare_releases(left: &Release, right: &Release) -> Ordering {
    let left_tag = tag_for_release(left);
    let right_tag = tag_for_release(right);
    match (
        parse_release_version(&left_tag),
        parse_release_version(&right_tag),
    ) {
        (Ok(left), Ok(right)) => left.cmp(&right),
        (Ok(_), Err(_)) => Ordering::Greater,
        (Err(_), Ok(_)) => Ordering::Less,
        (Err(_), Err(_)) => Ordering::Equal,
    }
}

fn has_exact_platform_asset(release: &Release) -> bool {
    let expected = platform_asset_identifier();
    release.assets.iter().any(|asset| asset.name == expected)
}

#[cfg(test)]
#[path = "release_check_tests.rs"]
mod tests;
