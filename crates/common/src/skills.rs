macro_rules! embedded {
    ($($path:literal,)*) => {
        &[$(($path, include_str!(concat!("skills/", $path))),)*]
    };
}

/// Skill files built into the binary, as `(relative path, content)`.
pub const EMBEDDED_SKILL_FILES: &[(&str, &str)] = embedded![
    "NOTICE.md",
    "agent-cli/SKILL.md",
    "agent-generator/SKILL.md",
    "cli-delegation/SKILL.md",
    "image-generator/SKILL.md",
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
];

/// Whether `name` is a skill RushDino ships.
pub fn is_bundled(name: &str) -> bool {
    EMBEDDED_SKILL_FILES
        .iter()
        .map(|(path, _)| *path)
        .any(|path| path.split('/').next() == Some(name))
}
