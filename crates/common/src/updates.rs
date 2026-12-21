//! Download and stage trusted stable releases without replacing the running binary.

use std::path::{Path, PathBuf};
use std::time::Duration;

use reqwest::Url;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::{AppError, Result};

const RELEASES_URL: &str =
    "https://api.github.com/repos/kienhaminh/rush_dino/releases?per_page=100";
const MAX_METADATA_BYTES: usize = 4 * 1024 * 1024;
const MAX_CHECKSUM_BYTES: usize = 4096;
const MAX_MANIFEST_BYTES: usize = 64 * 1024;
const MAX_SIGNATURE_BYTES: usize = 4096;
const MAX_BINARY_BYTES: usize = 128 * 1024 * 1024;
const METADATA_TIMEOUT: Duration = Duration::from_secs(20);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(180);

/// Pinned Ed25519 release signing public key (raw 32-byte verifying key in base64).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrustedSigningKey {
    pub id: &'static str,
    pub public_key_b64: &'static str,
}

/// Pinned Ed25519 release signing keys. Add a new entry before rotating the CI
/// `RELEASE_SIGNING_KEY` secret and remove retired keys only once older releases age out.
pub const TRUSTED_SIGNING_KEYS: &[TrustedSigningKey] = &[];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ManifestSignature {
    pub key_id: String,
    pub signature: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateMode {
    Off,
    Download,
    Auto,
}

impl UpdateMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Download => "download",
            Self::Auto => "auto",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<UpdateMode>,
    #[serde(
        default,
        alias = "held_version",
        skip_serializing_if = "Option::is_none"
    )]
    pub held_version: Option<String>,
    #[serde(
        default,
        alias = "activation_timeout_secs",
        skip_serializing_if = "Option::is_none"
    )]
    pub activation_timeout_secs: Option<u64>,
}

pub const DEFAULT_ACTIVATION_TIMEOUT_SECS: u64 = 90;
pub const MIN_ACTIVATION_TIMEOUT_SECS: u64 = 30;
pub const MAX_ACTIVATION_TIMEOUT_SECS: u64 = 300;

impl UpdateSettings {
    /// Returns the startup health wait duration clamped to safe operational bounds (`30..=300`s).
    pub fn activation_timeout(&self) -> Duration {
        let secs = self
            .activation_timeout_secs
            .unwrap_or(DEFAULT_ACTIVATION_TIMEOUT_SECS)
            .clamp(MIN_ACTIVATION_TIMEOUT_SECS, MAX_ACTIVATION_TIMEOUT_SECS);
        Duration::from_secs(secs)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckReceipt {
    pub at: String,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LastUpdateReceipt {
    pub version: String,
    pub status: String,
    pub at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FailureReceipt {
    pub version: String,
    pub message: String,
    pub at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InterruptedInstallInfo {
    pub version: String,
    pub phase: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostedUpdate {
    pub deployment_id: String,
    pub pending: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatusSnapshot {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hosted_update: Option<HostedUpdate>,
    pub current_version: String,
    pub install_supported: bool,
    pub managed_service: bool,
    pub mode: Option<UpdateMode>,
    pub effective_mode: UpdateMode,
    #[serde(default)]
    pub held_version: Option<String>,
    #[serde(default)]
    pub staged: Option<StagedUpdate>,
    #[serde(default)]
    pub last_check: Option<CheckReceipt>,
    #[serde(default)]
    pub last_update: Option<LastUpdateReceipt>,
    #[serde(default)]
    pub failure: Option<FailureReceipt>,
    #[serde(default)]
    pub interrupted_install: Option<InterruptedInstallInfo>,
    pub apply_requested: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StagedUpdate {
    pub version: String,
    pub path: PathBuf,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ReleaseMetadata {
    tag_name: String,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<ReleaseAsset>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ReleaseAsset {
    name: String,
    browser_download_url: String,
    digest: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct ReleasesCache {
    releases_url: String,
    #[serde(default)]
    etag: Option<String>,
    #[serde(default)]
    last_modified: Option<String>,
    releases: Vec<ReleaseMetadata>,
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

pub fn settings_path(home: &Path) -> PathBuf {
    home.join("updates/settings.json")
}

pub fn read_settings(home: &Path) -> Result<UpdateSettings> {
    let path = settings_path(home);
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|e| AppError::Validation(format!("invalid update settings: {e}"))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(UpdateSettings::default()),
        Err(e) => Err(e.into()),
    }
}

pub fn write_settings(home: &Path, settings: &UpdateSettings) -> Result<()> {
    directory(home)?;
    let bytes = serde_json::to_vec_pretty(settings).map_err(|e| AppError::Agent(e.to_string()))?;
    write_private_atomic(&settings_path(home), &bytes)
}

pub fn write_json_atomic(path: &Path, value: &impl Serialize) -> Result<()> {
    let bytes = serde_json::to_vec(value).map_err(|e| AppError::Agent(e.to_string()))?;
    write_private_atomic(path, &bytes)
}

fn write_private_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension(format!("{:032x}.tmp", rand::random::<u128>()));
    let result = (|| -> std::io::Result<()> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary)?;
        std::io::Write::write_all(&mut file, bytes)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        }
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temporary, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result.map_err(Into::into)
}

pub fn install_layout_supported(exe: &Path) -> bool {
    !cfg!(debug_assertions) && install_location_supported(exe, dirs::home_dir().as_deref())
}

pub fn install_location_supported(exe: &Path, home: Option<&Path>) -> bool {
    if exe.file_name().is_none_or(|name| name != "rushdino") {
        return false;
    }
    let Some(parent) = exe.parent() else {
        return false;
    };
    parent == Path::new("/usr/local/bin")
        || home.is_some_and(|home| parent == home.join(".local/bin"))
}

pub const PENDING_FILE: &str = "updates/pending.json";
const LEGACY_STAGED_FILE: &str = "updates/staged.json";

/// Removes the pending update metadata file (and any legacy `staged.json` record).
pub fn remove_pending(home: &Path) {
    let _ = std::fs::remove_file(home.join(PENDING_FILE));
    let _ = std::fs::remove_file(home.join(LEGACY_STAGED_FILE));
}

/// The recorded pending update, accepted only when it names the launcher's own file for its
/// version. Reads `updates/pending.json` first and falls back to legacy `updates/staged.json`.
/// A record pointing anywhere else is ignored rather than executed.
pub fn staged_update(home: &Path) -> Option<StagedUpdate> {
    let bytes = std::fs::read(home.join(PENDING_FILE))
        .or_else(|_| std::fs::read(home.join(LEGACY_STAGED_FILE)))
        .ok()?;
    let staged: StagedUpdate = serde_json::from_slice(&bytes).ok()?;
    let version = semver::Version::parse(&staged.version).ok()?;
    if staged.path != staged_binary_path(home, &version.to_string()) {
        tracing::warn!(
            path = %staged.path.display(),
            "ignoring a pending update outside the launcher's updates directory"
        );
        return None;
    }
    std::fs::symlink_metadata(&staged.path)
        .is_ok_and(|metadata| metadata.file_type().is_file())
        .then_some(staged)
}

pub fn persist_staged(home: &Path, staged: &StagedUpdate) -> Result<()> {
    directory(home)?;
    write_json_atomic(&home.join(PENDING_FILE), staged)?;
    let _ = std::fs::remove_file(home.join(LEGACY_STAGED_FILE));
    Ok(())
}

fn read_optional_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Option<T> {
    let bytes = std::fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub fn read_status_snapshot(
    home: &Path,
    install_supported: bool,
    managed_service: bool,
) -> Result<UpdateStatusSnapshot> {
    let settings = read_settings(home)?;
    let effective_mode = settings.mode.unwrap_or(if install_supported {
        UpdateMode::Auto
    } else {
        UpdateMode::Off
    });
    let installing_path = home.join("updates/installing.json");
    let interrupted_install = if installing_path.exists() {
        Some(
            read_optional_json::<InterruptedInstallInfo>(&installing_path).unwrap_or_else(|| {
                InterruptedInstallInfo {
                    version: "unknown".to_owned(),
                    phase: "unknown".to_owned(),
                }
            }),
        )
    } else {
        None
    };

    Ok(UpdateStatusSnapshot {
        hosted_update: None,
        current_version: current_version().to_owned(),
        install_supported,
        managed_service,
        mode: settings.mode,
        effective_mode,
        held_version: settings.held_version,
        staged: staged_update(home),
        last_check: read_optional_json::<CheckReceipt>(&home.join("updates/check.json")),
        last_update: read_optional_json::<LastUpdateReceipt>(
            &home.join("updates/last-update.json"),
        ),
        failure: read_optional_json::<FailureReceipt>(&home.join("updates/failure.json")),
        interrupted_install,
        apply_requested: home.join("updates/apply-request").exists(),
    })
}

/// Fetches the newest stable release and stages its exact platform executable when newer.
pub async fn stage_latest(home: &Path) -> Result<Option<StagedUpdate>> {
    stage_latest_for(home, current_version()).await
}

/// A managed launcher can outlive the executable version running in its child.
pub async fn stage_latest_for(home: &Path, active_version: &str) -> Result<Option<StagedUpdate>> {
    let client = update_client()?;
    stage_latest_from(&client, home, RELEASES_URL, active_version).await
}

async fn stage_latest_from(
    client: &reqwest::Client,
    home: &Path,
    releases_url: &str,
    active_version: &str,
) -> Result<Option<StagedUpdate>> {
    let releases = get_releases_cached(client, home, releases_url).await?;
    let Some(release) = select_latest_stable(&releases) else {
        return Ok(None);
    };
    let version = parse_stable_tag(&release.tag_name)?;
    let current = semver::Version::parse(active_version)
        .map_err(|e| AppError::Validation(format!("invalid current version: {e}")))?;
    if version <= current {
        return Ok(None);
    }
    stage_release(client, home, release).await.map(Some)
}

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

pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

pub fn release_channel_label(channel: ReleaseChannel) -> &'static str {
    match channel {
        ReleaseChannel::Stable => "stable",
        ReleaseChannel::Beta => "beta",
        ReleaseChannel::Pinned => "pinned",
    }
}

pub fn ensure_version_direction(
    current_version: &str,
    target_tag: &str,
    action: ReleaseAction,
) -> Result<()> {
    let target = parse_tag(target_tag)?;
    let current = semver::Version::parse(current_version).map_err(|e| {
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

pub const SKIPPED_VERSIONS_FILE: &str = "updates/skipped-versions.json";
const LEGACY_SKIPPED_VERSIONS_FILE: &str = "skipped_versions.json";

pub fn skipped_versions_path(home: &Path) -> PathBuf {
    home.join(SKIPPED_VERSIONS_FILE)
}

pub fn load_skipped_versions(home: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(skipped_versions_path(home))
        .or_else(|_| std::fs::read_to_string(home.join(LEGACY_SKIPPED_VERSIONS_FILE)));
    text.ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Which published release an operator asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReleaseSelector {
    Stable,
    Beta,
    Exact(String),
}

/// Fetches the selected release and stages its exact platform executable, verified against its
/// published SHA-256, whatever its version relative to the running one.
pub async fn stage_selected(home: &Path, selector: &ReleaseSelector) -> Result<StagedUpdate> {
    let client = update_client()?;
    stage_selected_from(&client, home, RELEASES_URL, selector).await
}

async fn stage_selected_from(
    client: &reqwest::Client,
    home: &Path,
    releases_url: &str,
    selector: &ReleaseSelector,
) -> Result<StagedUpdate> {
    let releases = get_releases_cached(client, home, releases_url).await?;
    let release = select_release(&releases, selector)?;
    stage_release(client, home, release).await
}

fn select_release<'a>(
    releases: &'a [ReleaseMetadata],
    selector: &ReleaseSelector,
) -> Result<&'a ReleaseMetadata> {
    let published = releases
        .iter()
        .filter(|r| !r.draft && select_binary(&r.assets).is_ok());
    let found = match selector {
        ReleaseSelector::Stable => select_latest_stable(releases),
        ReleaseSelector::Beta => published
            .filter_map(|r| parse_tag(&r.tag_name).ok().map(|v| (r, v)))
            .filter(|(_, v)| v.pre.as_str().starts_with("beta."))
            .max_by(|(_, a), (_, b)| a.cmp(b))
            .map(|(r, _)| r),
        ReleaseSelector::Exact(version) => {
            let tag = format!("v{}", version.trim_start_matches('v'));
            published.into_iter().find(|r| r.tag_name == tag)
        }
    };
    found.ok_or_else(|| {
        AppError::NotFound(format!(
            "no published {selector:?} release has the exact binary {}",
            platform_asset_name()
        ))
    })
}

/// Where a release of `version` is staged; the launcher accepts a staged update only here.
pub fn staged_binary_path(home: &Path, version: &str) -> PathBuf {
    home.join("updates").join(format!(
        "rushdino-{}-{}{}",
        version,
        platform_target(),
        std::env::consts::EXE_SUFFIX
    ))
}

fn update_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(DOWNLOAD_TIMEOUT)
        .user_agent(concat!("rushdino/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| AppError::Agent(format!("failed to create update client: {e}")))
}

async fn stage_release(
    client: &reqwest::Client,
    home: &Path,
    release: &ReleaseMetadata,
) -> Result<StagedUpdate> {
    let version = parse_tag(&release.tag_name)?;
    let binary = select_binary(&release.assets)?;
    let binary_url = github_release_url(
        &binary.browser_download_url,
        &release.tag_name,
        &binary.name,
    )?;
    let expected_hash = expected_asset_hash(client, release, binary).await?;

    let updates_dir = directory(home)?;
    let staging_path = updates_dir.join(format!(".download-{:032x}.tmp", rand::random::<u128>()));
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
    let final_path = staged_binary_path(home, &version.to_string());
    tokio::fs::rename(&staging_path, &final_path).await?;
    remove_other_staged_binaries(&updates_dir, &final_path);
    Ok(StagedUpdate {
        version: version.to_string(),
        path: final_path,
        sha256: expected_hash,
    })
}

/// Older staged releases are superseded by the one just staged; nothing refers to them.
fn remove_other_staged_binaries(updates_dir: &Path, keep: &Path) {
    let suffix = format!("-{}{}", platform_target(), std::env::consts::EXE_SUFFIX);
    let Ok(entries) = std::fs::read_dir(updates_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if path != keep
            && name.starts_with("rushdino-")
            && name.ends_with(&suffix)
            && entry.file_type().is_ok_and(|kind| kind.is_file())
        {
            let _ = std::fs::remove_file(path);
        }
    }
}

async fn expected_asset_hash(
    client: &reqwest::Client,
    release: &ReleaseMetadata,
    asset: &ReleaseAsset,
) -> Result<String> {
    expected_asset_hash_with_keys(client, release, asset, TRUSTED_SIGNING_KEYS).await
}

async fn expected_asset_hash_with_keys(
    client: &reqwest::Client,
    release: &ReleaseMetadata,
    asset: &ReleaseAsset,
    trusted_keys: &[TrustedSigningKey],
) -> Result<String> {
    let has_sig_asset = release.assets.iter().any(|a| a.name == "SHA256SUMS.sig");
    if !trusted_keys.is_empty() || has_sig_asset {
        let manifest = release
            .assets
            .iter()
            .find(|a| a.name == "SHA256SUMS")
            .ok_or_else(|| AppError::Validation("release is missing SHA256SUMS manifest".into()))?;
        let signature = release
            .assets
            .iter()
            .find(|a| a.name == "SHA256SUMS.sig")
            .ok_or_else(|| {
                AppError::Validation("release is missing required SHA256SUMS.sig signature".into())
            })?;
        let manifest_url = github_release_url(
            &manifest.browser_download_url,
            &release.tag_name,
            &manifest.name,
        )?;
        let sig_url = github_release_url(
            &signature.browser_download_url,
            &release.tag_name,
            &signature.name,
        )?;
        let manifest_bytes =
            get_bytes_bounded(client, manifest_url.as_str(), MAX_MANIFEST_BYTES).await?;
        let sig_bytes = get_bytes_bounded(client, sig_url.as_str(), MAX_SIGNATURE_BYTES).await?;
        return verify_and_extract_manifest_hash(
            &manifest_bytes,
            &sig_bytes,
            trusted_keys,
            &asset.name,
        );
    }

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

pub fn verify_and_extract_manifest_hash(
    manifest_bytes: &[u8],
    sig_bytes: &[u8],
    trusted_keys: &[TrustedSigningKey],
    exact_name: &str,
) -> Result<String> {
    verify_manifest_signature(manifest_bytes, sig_bytes, trusted_keys)?;
    let manifest_text = std::str::from_utf8(manifest_bytes)
        .map_err(|_| AppError::Validation("SHA256SUMS manifest is not valid UTF-8".into()))?;
    parse_manifest_hash(manifest_text, exact_name)
}

pub fn verify_manifest_signature(
    manifest_bytes: &[u8],
    sig_bytes: &[u8],
    trusted_keys: &[TrustedSigningKey],
) -> Result<()> {
    use base64::Engine as _;
    use ed25519_dalek::{Signature, VerifyingKey};

    if trusted_keys.is_empty() {
        return Err(AppError::Validation(
            "release includes SHA256SUMS.sig, but no trusted release signing keys are pinned"
                .into(),
        ));
    }
    let parsed: ManifestSignature = serde_json::from_slice(sig_bytes)
        .map_err(|e| AppError::Validation(format!("invalid SHA256SUMS.sig payload: {e}")))?;
    let trusted = trusted_keys
        .iter()
        .find(|key| key.id == parsed.key_id)
        .ok_or_else(|| {
            AppError::Validation(format!(
                "SHA256SUMS.sig references untrusted keyId `{}`",
                parsed.key_id
            ))
        })?;
    let pk_raw = base64::engine::general_purpose::STANDARD
        .decode(trusted.public_key_b64.trim())
        .map_err(|e| AppError::Validation(format!("invalid pinned signing key: {e}")))?;
    let pk_bytes: [u8; 32] = pk_raw
        .try_into()
        .map_err(|_| AppError::Validation("pinned signing key must be 32 bytes".into()))?;
    let verifying_key = VerifyingKey::from_bytes(&pk_bytes)
        .map_err(|e| AppError::Validation(format!("invalid pinned Ed25519 key: {e}")))?;
    let sig_raw = base64::engine::general_purpose::STANDARD
        .decode(parsed.signature.trim())
        .map_err(|e| AppError::Validation(format!("invalid SHA256SUMS signature base64: {e}")))?;
    let sig_bytes_arr: [u8; 64] = sig_raw
        .try_into()
        .map_err(|_| AppError::Validation("Ed25519 signature must be 64 bytes".into()))?;
    let signature = Signature::from_bytes(&sig_bytes_arr);
    verifying_key
        .verify_strict(manifest_bytes, &signature)
        .map_err(|_| AppError::Validation("SHA256SUMS Ed25519 signature check failed".into()))
}

pub fn parse_manifest_hash(manifest_text: &str, exact_name: &str) -> Result<String> {
    let mut matched: Option<String> = None;
    for raw_line in manifest_text.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let hash = parts.next().unwrap_or_default();
        let filename = parts.next().unwrap_or_default().trim_start_matches('*');
        if filename.is_empty() || parts.next().is_some() {
            return Err(AppError::Validation(
                "malformed line in SHA256SUMS manifest".into(),
            ));
        }
        validate_sha256(hash)?;
        if filename == exact_name {
            if matched.is_some() {
                return Err(AppError::Validation(format!(
                    "duplicate entry for {exact_name} in SHA256SUMS"
                )));
            }
            matched = Some(hash.to_ascii_lowercase());
        }
    }
    matched.ok_or_else(|| {
        AppError::Validation(format!(
            "SHA256SUMS does not contain entry for {exact_name}"
        ))
    })
}

/// Re-hash the staged bytes before a separate installer consumes them.
pub fn verify_staged(staged: &StagedUpdate) -> Result<()> {
    verify_artifact(&staged.path, &staged.sha256, "staged update")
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
        .filter_map(|r| parse_stable_tag(&r.tag_name).ok().map(|v| (r, v)))
        .max_by(|(_, a), (_, b)| a.cmp(b))
        .map(|(r, _)| r)
}

fn parse_tag(tag: &str) -> Result<semver::Version> {
    let value = tag.strip_prefix('v').unwrap_or(tag);
    semver::Version::parse(value)
        .map_err(|e| AppError::Validation(format!("invalid release tag {tag}: {e}")))
}

fn parse_stable_tag(tag: &str) -> Result<semver::Version> {
    let version = parse_tag(tag)?;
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

async fn get_releases_cached(
    client: &reqwest::Client,
    home: &Path,
    releases_url: &str,
) -> Result<Vec<ReleaseMetadata>> {
    let cache_path = home.join("updates/releases-cache.json");
    let existing = std::fs::read(&cache_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<ReleasesCache>(&bytes).ok())
        .filter(|cached| cached.releases_url == releases_url);

    let mut request = client.get(releases_url).timeout(METADATA_TIMEOUT);
    if let Some(cached) = &existing {
        if let Some(etag) = &cached.etag {
            request = request.header(reqwest::header::IF_NONE_MATCH, etag);
        }
        if let Some(last_modified) = &cached.last_modified {
            request = request.header(reqwest::header::IF_MODIFIED_SINCE, last_modified);
        }
    }
    let response = request
        .send()
        .await
        .map_err(|e| AppError::Agent(format!("GitHub request failed: {e}")))?;

    // Check 304 before error_for_status so conditional cache hits do not turn into errors or fail parsing.
    if response.status() == reqwest::StatusCode::NOT_MODIFIED {
        if let Some(cached) = existing {
            return Ok(cached.releases);
        }
    }

    let response = response
        .error_for_status()
        .map_err(|e| AppError::Agent(format!("GitHub request failed: {e}")))?;
    let etag = response
        .headers()
        .get(reqwest::header::ETAG)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let last_modified = response
        .headers()
        .get(reqwest::header::LAST_MODIFIED)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);

    let bytes = read_bounded_body(response, MAX_METADATA_BYTES).await?;
    let releases: Vec<ReleaseMetadata> = serde_json::from_slice(&bytes)
        .map_err(|e| AppError::Agent(format!("invalid GitHub releases response: {e}")))?;

    if etag.is_some() || last_modified.is_some() {
        let updated = ReleasesCache {
            releases_url: releases_url.to_owned(),
            etag,
            last_modified,
            releases: releases.clone(),
        };
        if let Err(error) = write_releases_cache(home, &cache_path, &updated) {
            tracing::warn!(%error, "failed to persist release metadata cache");
        }
    }

    Ok(releases)
}

fn write_releases_cache(home: &Path, path: &Path, cache: &ReleasesCache) -> Result<()> {
    directory(home)?;
    crate::fs_atomic::write_json_atomic(path, cache)?;
    Ok(())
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
    read_bounded_body(response, max).await
}

async fn read_bounded_body(mut response: reqwest::Response, max: usize) -> Result<Vec<u8>> {
    if response.content_length().is_some_and(|n| n > max as u64) {
        return Err(AppError::Validation(
            "GitHub response exceeds size limit".into(),
        ));
    }
    let mut bytes = Vec::new();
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
