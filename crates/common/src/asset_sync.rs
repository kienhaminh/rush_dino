//! Syncs published skills from the remote catalog into `<home>/skills/`. A manifest
//! (`.bundled_manifest.json`) records the hash of each shipped file, so a pristine file is
//! updated and a file the user changed is kept.
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tracing::info;

use crate::digest::sha256_hex;
use crate::error::{AppError, Result};

/// Default raw GitHub base URL for shipped skills.
pub const DEFAULT_SKILLS_BASE_URL: &str =
    "https://raw.githubusercontent.com/kienhaminh/rush_dino/main/crates/catalog/skills";

/// Fallback raw GitHub base URL used when the default `main` manifest is not yet published (404).
pub const FALLBACK_SKILLS_BASE_URL: &str =
    "https://raw.githubusercontent.com/kienhaminh/rush_dino/dev/crates/catalog/skills";

fn configured_skills_base_url() -> Option<String> {
    std::env::var("RUSHDINO_SKILLS_BASE_URL")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SkillSyncReport {
    pub installed: usize,
    pub updated: usize,
    pub up_to_date: usize,
    pub skipped_modified: usize,
    pub retired: usize,
}

#[derive(Debug, Clone, Deserialize)]
struct RemoteSkillManifest {
    files: Vec<RemoteSkillFile>,
}

impl RemoteSkillManifest {
    fn installation_order(mut self) -> Vec<RemoteSkillFile> {
        // A catalog from an older release can still list retired skills. Restoring
        // those files would shadow the enabled plugin that now owns the skill.
        self.files
            .retain(|file| !RETIRED_SKILL_PATHS.contains(&file.path.as_str()));
        // Search discovers a new skill as soon as SKILL.md exists. Install the
        // files it references first, one package at a time.
        fn key(file: &RemoteSkillFile) -> (&str, bool) {
            (
                file.path.split_once('/').map_or("", |(name, _)| name),
                file.path.ends_with("/SKILL.md"),
            )
        }
        self.files.sort_by(|a, b| key(a).cmp(&key(b)));
        self.files
    }
}

#[derive(Debug, Clone, Deserialize)]
struct RemoteSkillFile {
    path: String,
    sha256: String,
}

/// Path of the manifest file relative to `~/.rushdino/skills/`.
const MANIFEST_FILENAME: &str = ".bundled_manifest.json";
const RETIRED_SKILL_PATHS: &[&str] = &[
    "verify-work/SKILL.md",
    "project-glossary/SKILL.md",
    "setup-project-docs/SKILL.md",
    "setup-project-docs/domain.md",
    "plan-orchestration/SKILL.md",
    "workflow-orchestration/SKILL.md",
    "workflow-orchestration/references/graph.md",
    "avatar/SKILL.md",
    "avatar/evals/suite.json",
    "avatar/references/temperament.md",
    "avatar/references/body-kit.md",
    "avatar/references/motion.md",
    "avatar/scripts/anatomy_check.mjs",
    "library-research/SKILL.md",
    "spec-authoring/SKILL.md",
    "spec-bootstrap/SKILL.md",
    "spec-grilling/SKILL.md",
    "spec-verification/SKILL.md",
    "image-generator/evals/suite.json",
    "code-review/evals/suite.json",
    "codebase-design/evals/suite.json",
    "diagnosing-bugs/evals/suite.json",
    "handoff/evals/suite.json",
    "implement/evals/suite.json",
    "library-research/evals/suite.json",
    "project-glossary/evals/suite.json",
    "prototype/evals/suite.json",
    "resolving-merge-conflicts/evals/suite.json",
    "retro/evals/suite.json",
    "setup-project-docs/evals/suite.json",
    "spec-authoring/evals/suite.json",
    "spec-bootstrap/evals/suite.json",
    "spec-grilling/evals/suite.json",
    "spec-verification/evals/suite.json",
    "testing/evals/suite.json",
    "triage/evals/suite.json",
    "writing/evals/suite.json",
    "NOTICE.md",
    "agent-cli/SKILL.md",
    "agent-generator/SKILL.md",
    "code-review/SKILL.md",
    "codebase-design/SKILL.md",
    "diagnosing-bugs/SKILL.md",
    "handoff/SKILL.md",
    "implement/SKILL.md",
    "prototype/SKILL.md",
    "resolving-merge-conflicts/SKILL.md",
    "retro/SKILL.md",
    "team-coordination/SKILL.md",
    "testing/SKILL.md",
    "triage/SKILL.md",
    "writing/SKILL.md",
    "image-generator/SKILL.md",
    "art-direction/SKILL.md",
    "cli-delegation/SKILL.md",
    "design-handoff/SKILL.md",
    "design-iteration/SKILL.md",
    "emil-design-eng/LICENSE.txt",
    "emil-design-eng/SKILL.md",
    "emil-design-eng/references/interactions.md",
    "frontend-design/LICENSE.txt",
    "frontend-design/SKILL.md",
    "frontend-design/references/studio.md",
    "git-worktrees/SKILL.md",
    "modern-web-guidance/LICENSE.txt",
    "modern-web-guidance/SKILL.md",
    "modern-web-guidance/guides/accessibility.md",
    "modern-web-guidance/guides/color.md",
    "modern-web-guidance/guides/css-layout.md",
    "modern-web-guidance/guides/dialog.md",
    "modern-web-guidance/guides/forms.md",
    "modern-web-guidance/guides/motion.md",
    "modern-web-guidance/guides/navigation-drawer.md",
    "modern-web-guidance/guides/optimize-image-priority.md",
    "modern-web-guidance/guides/performance.md",
    "modern-web-guidance/guides/responsive-design.md",
    "modern-web-guidance/guides/size-aware-styling.md",
    "modern-web-guidance/guides/typography.md",
    "product-marketing/SKILL.md",
    "space-authoring/SKILL.md",
    "video/SKILL.md",
    "video/references/editing.md",
    "video-editing/SKILL.md",
    "video-understanding/SKILL.md",
    "visual-critique/SKILL.md",
    "visual-design/SKILL.md",
    "visual-research/SKILL.md",
];
/// Hashes of embedded skill files shipped before the manifest tracked them.
const UNTRACKED_SHIPPED_HASHES: &[(&str, &[&str])] = &[(
    "agent-cli/SKILL.md",
    &[
        "40b774b3b55649d6e76bfe0b950667849d37957bef294f5e0de6274a5077e440",
        "af06217749ff21dbaac4a917b6327be5e48111954328c559c0ba2ec52d900c69",
        "7881ba2fa1860a0c364e9ed7a308e68c3febf1eba3781b31d92df645b0464600",
        "91482c18ff12161925c0f6bc0fde8f5bc74d58336fe248522620461c4c7e1cd6",
    ],
)];

// ── Manifest ─────────────────────────────────────────────────────────────────

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct BundledManifest {
    /// Binary version that wrote this manifest (matches `CARGO_PKG_VERSION`).
    version: String,
    /// Maps skill relative path → SHA-256 hex of the file as it was originally
    /// downloaded. Used to detect user modifications before overwriting.
    files: HashMap<String, String>,
}

impl BundledManifest {
    fn load(skills_dir: &Path) -> Self {
        let path = skills_dir.join(MANIFEST_FILENAME);
        std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    fn save(&self, skills_dir: &Path) -> crate::error::Result<()> {
        let path = skills_dir.join(MANIFEST_FILENAME);
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| crate::error::AppError::Agent(format!("manifest serialize: {e}")))?;
        std::fs::write(&path, json)
            .map_err(|e| crate::error::AppError::Agent(format!("manifest write: {e}")))?;
        Ok(())
    }
}

// ── Public API ────────────────────────────────────────────────────────────────

/// Performs offline maintenance on `<home>/skills/` (creates the directory, retires
/// removed shipped skills if pristine, and migrates legacy frontmatter).
/// Use [`sync_skills_online`] to fetch and update shipped skills from the remote catalog.
pub fn ensure_bundled_core_skills(home: &Path) -> Result<()> {
    let skills_dir = home.join("skills");
    std::fs::create_dir_all(&skills_dir)?;
    let mut manifest = BundledManifest::load(&skills_dir);
    let mut manifest_changed = retire_removed_skills(&skills_dir, &mut manifest)?.0;
    manifest_changed |= migrate_legacy_skills(&skills_dir, &mut manifest)?;
    if manifest_changed {
        manifest.save(&skills_dir)?;
    }
    Ok(())
}

enum SyncError {
    ManifestNotFound(AppError),
    Other(AppError),
}

impl SyncError {
    fn into_app_error(self) -> AppError {
        match self {
            Self::ManifestNotFound(err) | Self::Other(err) => err,
        }
    }
}

/// Syncs shipped skills from the remote catalog (`RUSHDINO_SKILLS_BASE_URL` or
/// [`DEFAULT_SKILLS_BASE_URL`], falling back to [`FALLBACK_SKILLS_BASE_URL`] if the default
/// manifest returns HTTP 404) into `<home>/skills/`, verifying SHA-256 checksums and
/// preserving any locally modified files.
pub async fn sync_skills_online(home: &Path) -> Result<SkillSyncReport> {
    if let Some(base_url) = configured_skills_base_url() {
        return sync_skills_from(home, &base_url).await;
    }
    sync_skills_with_fallback(home, DEFAULT_SKILLS_BASE_URL, FALLBACK_SKILLS_BASE_URL).await
}

async fn sync_skills_with_fallback(
    home: &Path,
    primary_url: &str,
    fallback_url: &str,
) -> Result<SkillSyncReport> {
    match sync_skills_from_inner(home, primary_url).await {
        Ok(report) => Ok(report),
        Err(SyncError::ManifestNotFound(_)) => {
            tracing::debug!(
                primary = primary_url,
                fallback = fallback_url,
                "skills manifest not found at primary URL; retrying fallback"
            );
            sync_skills_from(home, fallback_url).await
        }
        Err(SyncError::Other(err)) => Err(err),
    }
}

/// Syncs shipped skills from `base_url` (which must host `manifest.json` and the skill files)
/// into `<home>/skills/`.
pub async fn sync_skills_from(home: &Path, base_url: &str) -> Result<SkillSyncReport> {
    sync_skills_from_inner(home, base_url)
        .await
        .map_err(SyncError::into_app_error)
}

async fn sync_skills_from_inner(
    home: &Path,
    base_url: &str,
) -> std::result::Result<SkillSyncReport, SyncError> {
    let (base_url, is_local) = validate_base_url(base_url).map_err(SyncError::Other)?;

    let mut client_builder = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent("rushdino");
    if is_local {
        client_builder = client_builder.no_proxy();
    }
    let client = client_builder
        .build()
        .map_err(|e| SyncError::Other(AppError::Agent(format!("skill sync client: {e}"))))?;

    let manifest_url = format!("{base_url}/manifest.json");
    let response =
        client.get(&manifest_url).send().await.map_err(|e| {
            SyncError::Other(AppError::Provider(format!("fetch skills manifest: {e}")))
        })?;
    let status = response.status();
    if !status.is_success() {
        let err = AppError::Provider(format!(
            "skills manifest ({manifest_url}) returned HTTP {status}"
        ));
        return if status == reqwest::StatusCode::NOT_FOUND {
            Err(SyncError::ManifestNotFound(err))
        } else {
            Err(SyncError::Other(err))
        };
    }
    let remote_manifest: RemoteSkillManifest = response.json().await.map_err(|e| {
        SyncError::Other(AppError::Validation(format!(
            "invalid skills manifest: {e}"
        )))
    })?;

    let skills_dir = home.join("skills");
    std::fs::create_dir_all(&skills_dir).map_err(|e| SyncError::Other(e.into()))?;

    let mut manifest = BundledManifest::load(&skills_dir);
    let (mut manifest_changed, retired) =
        retire_removed_skills(&skills_dir, &mut manifest).map_err(SyncError::Other)?;
    let mut report = SkillSyncReport {
        retired,
        ..Default::default()
    };

    for entry in remote_manifest.installation_order() {
        if !is_safe_relative_path(&entry.path) {
            return Err(SyncError::Other(AppError::Validation(format!(
                "unsafe skill path in manifest: {}",
                entry.path
            ))));
        }
        let destination = skills_dir.join(&entry.path);
        match classify_destination(&destination, &entry.path, &entry.sha256, &manifest) {
            DestinationAction::UpToDate => {
                if manifest.files.get(&entry.path).map(String::as_str)
                    != Some(entry.sha256.as_str())
                {
                    manifest.files.insert(entry.path, entry.sha256);
                    manifest_changed = true;
                }
                report.up_to_date += 1;
            }
            DestinationAction::SkipModified => {
                report.skipped_modified += 1;
            }
            DestinationAction::Write { previous_hash } => {
                let file_url = format!("{base_url}/{}", entry.path);
                let resp = client.get(&file_url).send().await.map_err(|e| {
                    SyncError::Other(AppError::Provider(format!(
                        "fetch skill {}: {e}",
                        entry.path
                    )))
                })?;
                if !resp.status().is_success() {
                    return Err(SyncError::Other(AppError::Provider(format!(
                        "skill {} returned HTTP {}",
                        entry.path,
                        resp.status()
                    ))));
                }
                let bytes = resp.bytes().await.map_err(|e| {
                    SyncError::Other(AppError::Provider(format!(
                        "read skill {}: {e}",
                        entry.path
                    )))
                })?;
                let actual_hash = sha256_hex(&bytes);
                if actual_hash != entry.sha256 {
                    return Err(SyncError::Other(AppError::Validation(format!(
                        "checksum mismatch for {}: expected {}, got {}",
                        entry.path, entry.sha256, actual_hash
                    ))));
                }
                if let Some(parent) = destination.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| SyncError::Other(e.into()))?;
                }
                // Only overwrite the exact version classified before the download.
                let unchanged = match std::fs::read(&destination) {
                    Ok(current) => previous_hash
                        .as_ref()
                        .is_some_and(|hash| *hash == sha256_hex(current)),
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                        previous_hash.is_none()
                    }
                    Err(err) => return Err(SyncError::Other(err.into())),
                };
                if !unchanged {
                    report.skipped_modified += 1;
                    continue;
                }
                std::fs::write(&destination, &bytes).map_err(|e| SyncError::Other(e.into()))?;
                manifest.files.insert(entry.path, entry.sha256);
                manifest_changed = true;
                if previous_hash.is_some() {
                    report.updated += 1;
                } else {
                    report.installed += 1;
                }
            }
        }
    }

    manifest_changed |=
        migrate_legacy_skills(&skills_dir, &mut manifest).map_err(SyncError::Other)?;
    if manifest_changed {
        manifest.save(&skills_dir).map_err(SyncError::Other)?;
    }
    Ok(report)
}

/// Offline test helper: syncs shipped skills from a local `source_dir` containing `manifest.json`
/// into `<home>/skills/` using the same manifest and edit-preservation logic as [`sync_skills_from`].
#[cfg(any(test, feature = "test-support"))]
pub fn sync_skills_from_dir(home: &Path, source_dir: &Path) -> Result<SkillSyncReport> {
    let skills_dir = home.join("skills");
    std::fs::create_dir_all(&skills_dir)?;
    let mut manifest = BundledManifest::load(&skills_dir);
    let (mut manifest_changed, retired) = retire_removed_skills(&skills_dir, &mut manifest)?;
    let mut report = SkillSyncReport {
        retired,
        ..Default::default()
    };

    let raw = std::fs::read_to_string(source_dir.join("manifest.json"))?;
    let remote_manifest: RemoteSkillManifest = serde_json::from_str(&raw)
        .map_err(|e| AppError::Validation(format!("invalid skills manifest: {e}")))?;

    for entry in remote_manifest.installation_order() {
        if !is_safe_relative_path(&entry.path) {
            return Err(AppError::Validation(format!(
                "unsafe skill path in manifest: {}",
                entry.path
            )));
        }
        let destination = skills_dir.join(&entry.path);
        match classify_destination(&destination, &entry.path, &entry.sha256, &manifest) {
            DestinationAction::UpToDate => {
                if manifest.files.get(&entry.path).map(String::as_str)
                    != Some(entry.sha256.as_str())
                {
                    manifest.files.insert(entry.path, entry.sha256);
                    manifest_changed = true;
                }
                report.up_to_date += 1;
            }
            DestinationAction::SkipModified => {
                report.skipped_modified += 1;
            }
            DestinationAction::Write { previous_hash } => {
                let bytes = std::fs::read(source_dir.join(&entry.path))?;
                let actual_hash = sha256_hex(&bytes);
                if actual_hash != entry.sha256 {
                    return Err(AppError::Validation(format!(
                        "checksum mismatch for {}: expected {}, got {}",
                        entry.path, entry.sha256, actual_hash
                    )));
                }
                if let Some(parent) = destination.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(&destination, &bytes)?;
                manifest.files.insert(entry.path, entry.sha256);
                manifest_changed = true;
                if previous_hash.is_some() {
                    report.updated += 1;
                } else {
                    report.installed += 1;
                }
            }
        }
    }

    manifest_changed |= migrate_legacy_skills(&skills_dir, &mut manifest)?;
    if manifest_changed {
        manifest.save(&skills_dir)?;
    }
    Ok(report)
}

enum DestinationAction {
    UpToDate,
    SkipModified,
    Write { previous_hash: Option<String> },
}

fn classify_destination(
    destination: &Path,
    rel_path: &str,
    expected_hash: &str,
    manifest: &BundledManifest,
) -> DestinationAction {
    if !destination.exists() {
        return DestinationAction::Write {
            previous_hash: None,
        };
    }
    let on_disk = sha256_file(destination);
    if on_disk == expected_hash {
        return DestinationAction::UpToDate;
    }
    let stored_hash = manifest
        .files
        .get(rel_path)
        .map(String::as_str)
        .unwrap_or("");
    let is_pristine_shipped = if stored_hash.is_empty() {
        was_shipped_untracked(rel_path, &on_disk)
    } else {
        on_disk == stored_hash
    };
    if is_pristine_shipped {
        DestinationAction::Write {
            previous_hash: Some(on_disk),
        }
    } else {
        DestinationAction::SkipModified
    }
}

fn retire_removed_skills(
    skills_dir: &Path,
    manifest: &mut BundledManifest,
) -> Result<(bool, usize)> {
    let mut changed = false;
    let mut retired_count = 0;
    // Keep both halves of a customized video skill usable. Its entry point
    // resolves editing.md relative to the old location.
    let keep_video = RETIRED_SKILL_PATHS
        .iter()
        .filter(|p| p.starts_with("video/"))
        .any(|path| {
            let file = skills_dir.join(path);
            file.exists()
                && manifest
                    .files
                    .get(*path)
                    .is_none_or(|hash| *hash != sha256_file(&file))
        });
    for path in RETIRED_SKILL_PATHS {
        if let Some(retired_hash) = manifest.files.remove(*path) {
            let retired = skills_dir.join(path);
            if !(keep_video && path.starts_with("video/"))
                && retired.exists()
                && sha256_file(&retired) == retired_hash
            {
                std::fs::remove_file(&retired)?;
                if let Some(parent) = retired.parent() {
                    let _ = std::fs::remove_dir(parent);
                }
                retired_count += 1;
            }
            changed = true;
        }
    }
    Ok((changed, retired_count))
}

fn is_safe_relative_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains('\\')
        && !path.contains('\0')
        && path != "manifest.json"
        && path != MANIFEST_FILENAME
        && !path
            .split('/')
            .any(|seg| seg.is_empty() || seg == "." || seg == "..")
}

fn validate_base_url(raw: &str) -> Result<(String, bool)> {
    let trimmed = raw.trim().trim_end_matches('/');
    let parsed = reqwest::Url::parse(trimmed)
        .map_err(|e| AppError::Validation(format!("invalid skills base URL: {e}")))?;
    let is_local = matches!(parsed.host_str(), Some("127.0.0.1" | "localhost"));
    if parsed.scheme() != "https" && !(is_local && parsed.scheme() == "http") {
        return Err(AppError::Validation(
            "skills base URL must use https".to_owned(),
        ));
    }
    Ok((trimmed.to_owned(), is_local))
}

/// Rewrites installed skills still in the pre-standard frontmatter. A tracked
/// pristine file stays pristine, so a later sync still updates it.
fn migrate_legacy_skills(
    skills_dir: &Path,
    manifest: &mut BundledManifest,
) -> crate::error::Result<bool> {
    let mut changed = false;
    for entry in std::fs::read_dir(skills_dir)? {
        let path = entry?.path().join("SKILL.md");
        let Ok(content) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Some(migrated) = crate::skill_format::migrate_legacy(&content) else {
            continue;
        };
        let pristine = sha256_hex(content.as_bytes());
        std::fs::write(&path, &migrated)?;
        info!(
            "asset_sync: migrated {} to the Agent Skills format",
            path.display()
        );
        let relative = path
            .strip_prefix(skills_dir)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        if let Some(stored) = manifest.files.get_mut(&relative) {
            if *stored == pristine {
                *stored = sha256_hex(migrated.as_bytes());
                changed = true;
            }
        }
    }
    Ok(changed)
}

// ── Helpers ───────────────────────────────────────────────────────────────────

fn was_shipped_untracked(path: &str, hash: &str) -> bool {
    UNTRACKED_SHIPPED_HASHES
        .iter()
        .any(|(p, hashes)| *p == path && hashes.contains(&hash))
}

fn sha256_file(path: &Path) -> String {
    sha256_hex(std::fs::read(path).unwrap_or_default())
}

#[cfg(test)]
#[path = "asset_sync_tests.rs"]
mod tests;
