/// Remote skill synchronization.
///
/// Non-core skills are downloaded from GitHub and cached in `~/.rushdino/skills/`.
/// A manifest file (`~/.rushdino/skills/.bundled_manifest.json`) tracks the
/// installed binary version and a SHA-256 hash of every bundled skill file.
///
/// On each `init` or `upgrade`:
/// - If the manifest version matches the running binary → nothing to do.
/// - If the version differs (or manifest is absent):
///   - Files that are absent or whose on-disk hash matches the stored original
///     hash (i.e. the user has not modified them) are re-downloaded.
///   - Files whose hash differs from the stored original are user-modified and
///     are left untouched; a warning is emitted instead.
///   - After all downloads complete the manifest is rewritten with the current
///     version and the fresh hashes.
///
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tracing::{info, warn};

use crate::digest::sha256_hex;
use crate::skills::{EMBEDDED_SKILL_FILES, SKILL_PATHS};

/// Base URL for raw file access on GitHub. Points to the `main` branch of the
/// canonical repository. Override with the `RUSHDINO_ASSETS_BASE` environment
/// variable for forks or local development.
const DEFAULT_GITHUB_RAW_BASE: &str =
    "https://raw.githubusercontent.com/kienhaminh/rush_dino/refs/heads/main/crates/common/src";

/// Path of the manifest file relative to `~/.rushdino/skills/`.
const MANIFEST_FILENAME: &str = ".bundled_manifest.json";
const RETIRED_SKILL_PATHS: &[&str] = &[
    "plan-orchestration/SKILL.md",
    "avatar/SKILL.md",
    "avatar/evals/suite.json",
    "avatar/references/temperament.md",
    "avatar/references/body-kit.md",
    "avatar/references/motion.md",
    "avatar/scripts/anatomy_check.mjs",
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

fn assets_base() -> String {
    std::env::var("RUSHDINO_ASSETS_BASE").unwrap_or_else(|_| DEFAULT_GITHUB_RAW_BASE.to_owned())
}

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

/// Version-aware skill sync.  Called from both `rushdino init` and
/// `rushdino upgrade`.
///
pub async fn sync_bundled_assets(home: &Path) -> crate::error::Result<()> {
    ensure_bundled_core_skills(home)?;

    // Skills: version + hash-aware sync.
    sync_bundled_skills(home).await?;
    ensure_bundled_core_skills(home)
}

/// Install the embedded skills before any network sync. Existing untracked
/// files are treated as user-owned unless they match a version RushDino
/// shipped; tracked pristine files are updated to the embedded version while
/// tracked modifications are preserved.
pub fn ensure_bundled_core_skills(home: &Path) -> crate::error::Result<()> {
    let skills_dir = home.join("skills");
    std::fs::create_dir_all(&skills_dir)?;
    let mut manifest = BundledManifest::load(&skills_dir);
    let mut manifest_changed = false;

    for path in RETIRED_SKILL_PATHS {
        if let Some(retired_hash) = manifest.files.remove(*path) {
            let retired = skills_dir.join(path);
            if retired.exists() && sha256_file(&retired) == retired_hash {
                std::fs::remove_file(&retired)?;
                if let Some(parent) = retired.parent() {
                    let _ = std::fs::remove_dir(parent);
                }
            }
            manifest_changed = true;
        }
    }

    for (path, content) in EMBEDDED_SKILL_FILES {
        let destination = skills_dir.join(path);
        let bundled_hash = sha256_hex(content.as_bytes());
        let stored_hash = manifest.files.get(*path).map(String::as_str).unwrap_or("");
        let refresh = if !destination.exists() {
            true
        } else if stored_hash.is_empty() {
            let on_disk = sha256_file(&destination);
            on_disk == bundled_hash || was_shipped_untracked(path, &on_disk)
        } else {
            stored_hash != bundled_hash && sha256_file(&destination) == stored_hash
        };
        if refresh {
            if let Some(parent) = destination.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&destination, content)?;
            manifest.files.insert((*path).to_owned(), bundled_hash);
            manifest_changed = true;
        }
    }

    manifest_changed |= migrate_legacy_skills(&skills_dir, &mut manifest)?;
    if manifest_changed {
        manifest.save(&skills_dir)?;
    }
    Ok(())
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

// ── Skill sync (version + hash aware) ────────────────────────────────────────

async fn sync_bundled_skills(home: &Path) -> crate::error::Result<()> {
    let skills_dir = home.join("skills");
    let current_version = env!("CARGO_PKG_VERSION");
    let base = assets_base();

    let manifest = BundledManifest::load(&skills_dir);

    if manifest.version == current_version {
        info!(
            "asset_sync: bundled skills are up-to-date (v{})",
            current_version
        );
        return Ok(());
    }

    info!(
        "asset_sync: skill version mismatch (installed={:?}, current={}) — syncing",
        if manifest.version.is_empty() {
            "none"
        } else {
            &manifest.version
        },
        current_version
    );

    // Determine which skill files need (re-)downloading.
    let mut pending: Vec<(String, PathBuf)> = Vec::new();
    let mut skipped_modified: Vec<&str> = Vec::new();

    for rel_path in SKILL_PATHS {
        let dest = skills_dir.join(rel_path);

        if dest.exists() {
            let on_disk_hash = sha256_file(&dest);
            let stored_hash = manifest
                .files
                .get(*rel_path)
                .map(String::as_str)
                .unwrap_or("");

            if !stored_hash.is_empty() && on_disk_hash != stored_hash {
                // User modified this file — preserve it.
                skipped_modified.push(rel_path);
                continue;
            }
        }

        // File is absent or pristine — queue for download.
        pending.push((format!("{base}/skills/{rel_path}"), dest));
    }

    for path in &skipped_modified {
        warn!("asset_sync: skipping modified skill file (user changes preserved): {path}");
    }

    if pending.is_empty() && skipped_modified.len() == SKILL_PATHS.len() {
        info!("asset_sync: all skill files are user-modified — updating manifest version only");
        let new_manifest = BundledManifest {
            version: current_version.to_owned(),
            files: manifest.files,
        };
        new_manifest.save(&skills_dir)?;
        return Ok(());
    }

    // Download all pending files concurrently.
    let client = build_http_client()?;
    let results = download_all(&client, pending.clone()).await;

    let (ok, failed): (Vec<_>, Vec<_>) = results.into_iter().partition(Result::is_ok);
    for err in failed {
        warn!("asset_sync: {}", err.unwrap_err());
    }
    info!(
        "asset_sync: {} skill file(s) updated, {} skipped (user-modified)",
        ok.len(),
        skipped_modified.len()
    );

    // Rebuild manifest: start from the old entries, then update hashes for
    // every successfully downloaded file.
    let mut new_files = manifest.files;
    for (_, dest) in &pending {
        if dest.exists() {
            let rel = dest
                .strip_prefix(&skills_dir)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            new_files.insert(rel, sha256_file(dest));
        }
    }

    BundledManifest {
        version: current_version.to_owned(),
        files: new_files,
    }
    .save(&skills_dir)?;

    Ok(())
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

fn build_http_client() -> crate::error::Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent(concat!("rushdino/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| crate::error::AppError::Agent(format!("asset_sync: http client: {e}")))
}

/// Spawns one task per `(url, dest)` pair and awaits all of them.
async fn download_all(
    client: &reqwest::Client,
    pending: Vec<(String, PathBuf)>,
) -> Vec<crate::error::Result<()>> {
    let mut handles = Vec::with_capacity(pending.len());
    for (url, dest) in pending {
        let client = client.clone();
        handles.push(tokio::spawn(async move {
            fetch_and_write(client, url, dest).await
        }));
    }

    let mut results = Vec::with_capacity(handles.len());
    for handle in handles {
        match handle.await {
            Ok(r) => results.push(r),
            Err(join_err) => results.push(Err(crate::error::AppError::Agent(format!(
                "download task panicked: {join_err}"
            )))),
        }
    }
    results
}

/// Fetches `url` and writes the body to `dest`, creating parent directories as needed.
async fn fetch_and_write(
    client: reqwest::Client,
    url: String,
    dest: PathBuf,
) -> crate::error::Result<()> {
    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent).await.map_err(|e| {
            crate::error::AppError::Agent(format!("create dir {}: {e}", parent.display()))
        })?;
    }

    let response = client
        .get(&url)
        .send()
        .await
        .map_err(|e| crate::error::AppError::Agent(format!("GET {url}: {e}")))?;

    if !response.status().is_success() {
        return Err(crate::error::AppError::Agent(format!(
            "GET {url}: HTTP {}",
            response.status()
        )));
    }

    let bytes = response
        .bytes()
        .await
        .map_err(|e| crate::error::AppError::Agent(format!("read body {url}: {e}")))?;

    tokio::fs::write(&dest, &bytes)
        .await
        .map_err(|e| crate::error::AppError::Agent(format!("write {}: {e}", dest.display())))?;

    info!(
        "asset_sync: ✔ {}",
        dest.file_name().unwrap_or_default().to_string_lossy()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_workflow_skill_is_seeded_offline_and_user_edits_are_preserved() {
        let home = tempfile::tempdir().unwrap();
        let skills_dir = home.path().join("skills");
        std::fs::create_dir_all(&skills_dir).unwrap();
        let retired = skills_dir.join("plan-orchestration/SKILL.md");
        let retired_content = "old managed Plan skill";
        std::fs::create_dir_all(retired.parent().unwrap()).unwrap();
        std::fs::write(&retired, retired_content).unwrap();
        let mut manifest = BundledManifest {
            version: "old".to_owned(),
            ..Default::default()
        };
        manifest.files.insert(
            "plan-orchestration/SKILL.md".to_owned(),
            sha256_hex(retired_content.as_bytes()),
        );
        for path in RETIRED_SKILL_PATHS
            .iter()
            .filter(|p| p.starts_with("avatar/"))
        {
            let file = skills_dir.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, retired_content).unwrap();
            manifest
                .files
                .insert((*path).to_owned(), sha256_hex(retired_content.as_bytes()));
        }
        let custom_avatar = skills_dir.join("avatar/references/motion.md");
        std::fs::write(&custom_avatar, "custom animation guidance").unwrap();
        let untracked_avatar = skills_dir.join("avatar/custom.json");
        std::fs::write(&untracked_avatar, "{}").unwrap();
        manifest.save(&skills_dir).unwrap();

        ensure_bundled_core_skills(home.path()).unwrap();
        assert!(!retired.exists(), "the previous managed skill is retired");
        assert!(!skills_dir.join("avatar/SKILL.md").exists());
        assert!(!skills_dir.join("avatar/scripts/anatomy_check.mjs").exists());
        assert_eq!(
            std::fs::read_to_string(custom_avatar).unwrap(),
            "custom animation guidance"
        );
        assert!(untracked_avatar.exists());

        let skill_path = home
            .path()
            .join("skills")
            .join("workflow-orchestration/SKILL.md");
        assert_eq!(
            std::fs::read_to_string(&skill_path).unwrap(),
            crate::skills::WORKFLOW_ORCHESTRATION_SKILL
        );

        let customized = "---\nname: workflow-orchestration\ndescription: local\n---\ncustom";
        std::fs::write(&skill_path, customized).unwrap();
        ensure_bundled_core_skills(home.path()).unwrap();
        assert_eq!(std::fs::read_to_string(skill_path).unwrap(), customized);
    }
}
