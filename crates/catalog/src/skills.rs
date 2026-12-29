/// Relative paths of shipped skill files under `crates/catalog/skills/`.
pub const BUNDLED_SKILL_PATHS: &[&str] = include!(concat!(env!("OUT_DIR"), "/skill_paths.rs"));

/// Whether `name` is a skill RushDino ships.
pub fn is_bundled(name: &str) -> bool {
    BUNDLED_SKILL_PATHS
        .iter()
        .any(|path| path.split('/').next() == Some(name))
}
