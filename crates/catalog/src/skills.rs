/// Relative paths of shipped skill files under `crates/catalog/skills/`.
pub const BUNDLED_SKILL_PATHS: &[&str] = &[
    "interactive-ui/SKILL.md",
    "manage-bots/SKILL.md",
    "skill-creator/SKILL.md",
    "verify-work/SKILL.md",
    "video/SKILL.md",
    "video/references/editing.md",
];

/// Whether `name` is a skill RushDino ships.
pub fn is_bundled(name: &str) -> bool {
    BUNDLED_SKILL_PATHS
        .iter()
        .any(|path| path.split('/').next() == Some(name))
}
