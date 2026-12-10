macro_rules! embedded {
    ($($path:literal,)*) => {
        &[$(($path, include_str!(concat!("skills/", $path))),)*]
    };
}

/// Skill files built into the binary, as `(relative path, content)`.
pub const EMBEDDED_SKILL_FILES: &[(&str, &str)] =
    embedded!["cli-delegation/SKILL.md", "git-worktrees/SKILL.md",];

/// Whether `name` is a skill RushDino ships.
pub fn is_bundled(name: &str) -> bool {
    EMBEDDED_SKILL_FILES
        .iter()
        .map(|(path, _)| *path)
        .any(|path| path.split('/').next() == Some(name))
}
