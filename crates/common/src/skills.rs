macro_rules! embedded {
    ($($path:literal,)*) => {
        &[$(($path, include_str!(concat!("skills/", $path))),)*]
    };
}

/// Skill files built into the binary, as `(relative path, content)`.
pub const EMBEDDED_SKILL_FILES: &[(&str, &str)] = embedded![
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
    "visual-critique/SKILL.md",
    "visual-design/SKILL.md",
    "visual-research/SKILL.md",
];

/// Whether `name` is a skill RushDino ships.
pub fn is_bundled(name: &str) -> bool {
    EMBEDDED_SKILL_FILES
        .iter()
        .map(|(path, _)| *path)
        .any(|path| path.split('/').next() == Some(name))
}
