//! Download and stage trusted stable releases without replacing the running binary.

use std::path::{Path, PathBuf};
use std::time::Duration;

use reqwest::Url;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::{release_check::current_version, AppError, Result};

const RELEASES_URL: &str =
    "https://api.github.com/repos/kienhaminh/rush_dino/releases?per_page=100";
const MAX_METADATA_BYTES: usize = 4 * 1024 * 1024;
const MAX_CHECKSUM_BYTES: usize = 4096;
const MAX_BINARY_BYTES: usize = 128 * 1024 * 1024;
const METADATA_TIMEOUT: Duration = Duration::from_secs(20);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(180);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StagedUpdate {
    pub version: String,
    pub path: PathBuf,
    pub sha256: String,
    #[serde(default)]
    pub supervisor: Option<StagedArtifact>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StagedArtifact {
    pub path: PathBuf,
    pub sha256: String,
}

#[derive(Debug, Deserialize)]
struct ReleaseMetadata {
    tag_name: String,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<ReleaseAsset>,
}

#[derive(Debug, Deserialize)]
struct ReleaseAsset {
    name: String,
    browser_download_url: String,
    digest: Option<String>,
}

/// Private per-home state and staging directory shared by the updater adapters.
pub fn directory(home: &Path) -> Result<PathBuf> {
    let directory = home.join("updates");
    std::fs::create_dir_all(&directory)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(directory)
}

/// Fetches the newest stable release and stages its exact platform executable when newer.
pub async fn stage_latest(home: &Path) -> Result<Option<StagedUpdate>> {
    stage_latest_for(home, current_version()).await
}

/// A managed launcher can outlive the executable version running in its child.
pub async fn stage_latest_for(home: &Path, active_version: &str) -> Result<Option<StagedUpdate>> {
    let client = reqwest::Client::builder()
        .user_agent(concat!("rushdino/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| AppError::Agent(format!("failed to create update client: {e}")))?;
    stage_latest_from(&client, home, RELEASES_URL, active_version).await
}

async fn stage_latest_from(
    client: &reqwest::Client,
    home: &Path,
    releases_url: &str,
    active_version: &str,
) -> Result<Option<StagedUpdate>> {
    let releases: Vec<ReleaseMetadata> =
        get_json_bounded(client, releases_url, MAX_METADATA_BYTES).await?;
    let Some(release) = select_latest_stable(&releases) else {
        return Ok(None);
    };
    let version = parse_stable_tag(&release.tag_name)?;
    let current = semver::Version::parse(active_version)
        .map_err(|e| AppError::Validation(format!("invalid current version: {e}")))?;
    if version <= current {
        return Ok(None);
    }

    let binary = select_binary(&release.assets)?;
    let binary_url = github_release_url(
        &binary.browser_download_url,
        &release.tag_name,
        &binary.name,
    )?;
    let expected_hash = expected_asset_hash(client, release, binary).await?;

    let updates_dir = directory(home)?;
    let staging_path = updates_dir.join(format!(".staging-{:032x}", rand::random::<u128>()));
    let supervisor = if cfg!(target_os = "macos") {
        let helper = select_supervisor(&release.assets)?;
        let helper_name = helper.name.clone();
        let helper_url = github_release_url(
            &helper.browser_download_url,
            &release.tag_name,
            &helper.name,
        )?;
        let helper_hash = expected_asset_hash(client, release, helper).await?;
        let helper_staging = updates_dir.join(format!(".staging-{:032x}", rand::random::<u128>()));
        Some((helper_url, helper_hash, helper_staging, helper_name))
    } else {
        None
    };
    let result = download_and_stage(
        client,
        &binary_url,
        &staging_path,
        MAX_BINARY_BYTES,
        &expected_hash,
    )
    .await;
    if let Err(error) = result {
        let _ = tokio::fs::remove_file(&staging_path).await;
        return Err(error);
    }
    let mut cleanup = TemporaryDownloads(vec![staging_path.clone()]);
    let staged_supervisor = if let Some((url, hash, helper_staging, helper_name)) = supervisor {
        if let Err(error) =
            download_and_stage(client, &url, &helper_staging, MAX_BINARY_BYTES, &hash).await
        {
            let _ = tokio::fs::remove_file(&staging_path).await;
            let _ = tokio::fs::remove_file(&helper_staging).await;
            return Err(error);
        }
        cleanup.0.push(helper_staging.clone());
        Some((hash, helper_staging, helper_name))
    } else {
        None
    };
    let final_path = updates_dir.join(format!(
        "rushdino-{}-{}{}",
        version,
        platform_target(),
        std::env::consts::EXE_SUFFIX
    ));
    tokio::fs::rename(&staging_path, &final_path).await?;
    let supervisor = if let Some((hash, helper_staging, helper_name)) = staged_supervisor {
        let path = updates_dir.join(format!("{}-{}", helper_name, version));
        tokio::fs::rename(&helper_staging, &path).await?;
        Some(StagedArtifact { path, sha256: hash })
    } else {
        None
    };
    Ok(Some(StagedUpdate {
        version: version.to_string(),
        path: final_path,
        sha256: expected_hash,
        supervisor,
    }))
}

async fn expected_asset_hash(
    client: &reqwest::Client,
    release: &ReleaseMetadata,
    asset: &ReleaseAsset,
) -> Result<String> {
    match asset.digest.as_deref() {
        Some(digest) => parse_digest(digest),
        None => {
            let checksum_name = format!("{}.sha256", asset.name);
            let checksum = release
                .assets
                .iter()
                .find(|candidate| candidate.name == checksum_name)
                .ok_or_else(|| {
                    AppError::Validation(format!(
                        "asset {} has no SHA-256 digest or exact .sha256 companion",
                        asset.name
                    ))
                })?;
            let url = github_release_url(
                &checksum.browser_download_url,
                &release.tag_name,
                &checksum.name,
            )?;
            let bytes = get_bytes_bounded(client, url.as_str(), MAX_CHECKSUM_BYTES).await?;
            let text = std::str::from_utf8(&bytes)
                .map_err(|_| AppError::Validation("checksum file is not UTF-8".into()))?;
            parse_checksum(text, &asset.name)
        }
    }
}

/// Re-hash the staged bytes before a separate installer consumes them.
pub fn verify_staged(staged: &StagedUpdate) -> Result<()> {
    verify_artifact(&staged.path, &staged.sha256, "staged update")?;
    if let Some(supervisor) = &staged.supervisor {
        verify_artifact(&supervisor.path, &supervisor.sha256, "staged supervisor")?;
    }
    Ok(())
}

fn verify_artifact(path: &Path, expected: &str, label: &str) -> Result<()> {
    let actual = hash_file(path)?;
    if !constant_time_hex_eq(&actual, expected) {
        return Err(AppError::Validation(format!("{label} checksum mismatch")));
    }
    Ok(())
}

fn select_latest_stable(releases: &[ReleaseMetadata]) -> Option<&ReleaseMetadata> {
    releases
        .iter()
        .filter(|r| !r.draft && !r.prerelease)
        .filter(|r| select_binary(&r.assets).is_ok())
        .filter(|r| !cfg!(target_os = "macos") || select_supervisor(&r.assets).is_ok())
        .filter_map(|r| parse_stable_tag(&r.tag_name).ok().map(|v| (r, v)))
        .max_by(|(_, a), (_, b)| a.cmp(b))
        .map(|(r, _)| r)
}

fn parse_stable_tag(tag: &str) -> Result<semver::Version> {
    let value = tag.strip_prefix('v').unwrap_or(tag);
    let version = semver::Version::parse(value)
        .map_err(|e| AppError::Validation(format!("invalid release tag {tag}: {e}")))?;
    if !version.pre.is_empty() {
        return Err(AppError::Validation(format!(
            "release tag {tag} is a prerelease"
        )));
    }
    Ok(version)
}

fn platform_target() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => "linux-x86_64",
        ("linux", "aarch64") => "linux-aarch64",
        ("macos", "x86_64") => "macos-x86_64",
        ("macos", "aarch64") => "macos-aarch64",
        ("windows", "x86_64") => "windows-x86_64",
        _ => "unsupported-platform",
    }
}

fn platform_asset_name() -> String {
    format!(
        "rushdino-{}{}",
        platform_target(),
        std::env::consts::EXE_SUFFIX
    )
}

fn supervisor_asset_name() -> String {
    format!("rushdino-supervisor-{}", platform_target())
}

fn select_supervisor(assets: &[ReleaseAsset]) -> Result<&ReleaseAsset> {
    let name = supervisor_asset_name();
    assets
        .iter()
        .find(|asset| asset.name == name)
        .ok_or_else(|| AppError::NotFound(format!("release has no exact supervisor asset {name}")))
}

fn select_binary(assets: &[ReleaseAsset]) -> Result<&ReleaseAsset> {
    let name = platform_asset_name();
    assets
        .iter()
        .find(|asset| asset.name == name)
        .ok_or_else(|| AppError::NotFound(format!("release has no exact binary asset {name}")))
}

fn parse_digest(digest: &str) -> Result<String> {
    let hash = digest
        .strip_prefix("sha256:")
        .ok_or_else(|| AppError::Validation("GitHub asset digest is not SHA-256".into()))?;
    validate_sha256(hash)?;
    Ok(hash.to_ascii_lowercase())
}

fn parse_checksum(text: &str, exact_name: &str) -> Result<String> {
    let line = text.lines().next().unwrap_or_default().trim();
    let mut parts = line.split_whitespace();
    let hash = parts.next().unwrap_or_default();
    let filename = parts.next().unwrap_or_default().trim_start_matches('*');
    if filename != exact_name || parts.next().is_some() {
        return Err(AppError::Validation(
            "checksum does not name the exact release binary".into(),
        ));
    }
    validate_sha256(hash)?;
    Ok(hash.to_ascii_lowercase())
}

fn validate_sha256(hash: &str) -> Result<()> {
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(AppError::Validation("invalid SHA-256 checksum".into()));
    }
    Ok(())
}

fn github_release_url(value: &str, tag: &str, asset_name: &str) -> Result<Url> {
    let url = Url::parse(value)
        .map_err(|e| AppError::Validation(format!("invalid release asset URL: {e}")))?;
    let path = format!("/kienhaminh/rush_dino/releases/download/{tag}/{asset_name}");
    if url.scheme() != "https" || url.host_str() != Some("github.com") || url.path() != path {
        return Err(AppError::Validation(
            "release asset URL must match the selected GitHub release asset".into(),
        ));
    }
    Ok(url)
}

async fn get_json_bounded<T: for<'de> Deserialize<'de>>(
    client: &reqwest::Client,
    url: &str,
    max: usize,
) -> Result<T> {
    let bytes = get_bytes_bounded(client, url, max).await?;
    serde_json::from_slice(&bytes)
        .map_err(|e| AppError::Agent(format!("invalid GitHub releases response: {e}")))
}

async fn get_bytes_bounded(client: &reqwest::Client, url: &str, max: usize) -> Result<Vec<u8>> {
    let response = client
        .get(url)
        .timeout(METADATA_TIMEOUT)
        .send()
        .await
        .map_err(|e| AppError::Agent(format!("GitHub request failed: {e}")))?
        .error_for_status()
        .map_err(|e| AppError::Agent(format!("GitHub request failed: {e}")))?;
    if response.content_length().is_some_and(|n| n > max as u64) {
        return Err(AppError::Validation(
            "GitHub response exceeds size limit".into(),
        ));
    }
    let mut bytes = Vec::new();
    let mut response = response;
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| AppError::Agent(format!("GitHub response interrupted: {e}")))?
    {
        if bytes.len().saturating_add(chunk.len()) > max {
            return Err(AppError::Validation(
                "GitHub response exceeds size limit".into(),
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

struct TemporaryDownloads(Vec<PathBuf>);
impl Drop for TemporaryDownloads {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = std::fs::remove_file(path);
        }
    }
}

async fn download_and_stage(
    client: &reqwest::Client,
    url: &Url,
    path: &Path,
    max: usize,
    expected_hash: &str,
) -> Result<()> {
    let response = client
        .get(url.clone())
        .timeout(DOWNLOAD_TIMEOUT)
        .send()
        .await
        .map_err(|e| AppError::Agent(format!("update download failed: {e}")))?
        .error_for_status()
        .map_err(|e| AppError::Agent(format!("update download failed: {e}")))?;
    if response.content_length().is_some_and(|n| n > max as u64) {
        return Err(AppError::Validation(
            "update binary exceeds size limit".into(),
        ));
    }
    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .await?;
    let mut cleanup = TemporaryDownloads(vec![path.to_owned()]);
    let mut hasher = Sha256::new();
    let mut size = 0usize;
    let mut response = response;
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| AppError::Agent(format!("update download interrupted: {e}")))?
    {
        size = size.saturating_add(chunk.len());
        if size > max {
            return Err(AppError::Validation(
                "update binary exceeds size limit".into(),
            ));
        }
        hasher.update(&chunk);
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    file.sync_all().await?;
    drop(file);
    let actual = hex::encode(hasher.finalize());
    if !constant_time_hex_eq(&actual, expected_hash) {
        return Err(AppError::Validation(
            "downloaded update checksum mismatch".into(),
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = tokio::fs::metadata(path).await?.permissions();
        permissions.set_mode(0o755);
        tokio::fs::set_permissions(path, permissions).await?;
    }
    cleanup.0.clear();
    Ok(())
}

fn hash_file(path: &Path) -> Result<String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn constant_time_hex_eq(left: &str, right: &str) -> bool {
    left.len() == right.len()
        && left
            .bytes()
            .zip(right.bytes())
            .fold(0u8, |diff, (a, b)| diff | (a ^ b))
            == 0
}

#[cfg(test)]
#[path = "updates_tests.rs"]
mod tests;
