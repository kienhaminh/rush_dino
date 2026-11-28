//! Installs the skills embedded in the binary into `<home>/skills/`. A manifest
//! (`.bundled_manifest.json`) records the hash of each shipped file, so a pristine file is
//! updated and a file the user changed is kept.
use std::collections::HashMap;
use std::path::Path;

use tracing::info;

use crate::digest::sha256_hex;
use crate::skills::EMBEDDED_SKILL_FILES;

/// Path of the manifest file relative to `~/.rushdino/skills/`.
const MANIFEST_FILENAME: &str = ".bundled_manifest.json";
const RETIRED_SKILL_PATHS: &[&str] = &[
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

/// Installs the embedded skills. Existing untracked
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
mod tests {
    use super::*;

    #[test]
    fn core_skill_is_seeded_offline_and_user_edits_are_preserved() {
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

        let skill_path = home.path().join("skills").join("team-coordination/SKILL.md");
        assert_eq!(
            std::fs::read_to_string(&skill_path).unwrap(),
            include_str!("skills/team-coordination/SKILL.md")
        );

        let customized = "---\nname: team-coordination\ndescription: local\n---\ncustom";
        std::fs::write(&skill_path, customized).unwrap();
        ensure_bundled_core_skills(home.path()).unwrap();
        assert_eq!(std::fs::read_to_string(skill_path).unwrap(), customized);
    }
}
