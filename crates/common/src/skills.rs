/// Relative paths of synced skill files (relative to `~/.rushdino/skills/`).
///
/// These are downloaded from GitHub on first run via `asset_sync::sync_bundled_assets`
/// and cached in `~/.rushdino/skills/<relative_path>`.
pub const SKILL_PATHS: &[&str] = &[
    "skill-creator/SKILL.md",
    "skill-creator/agents/grader.md",
    "skill-creator/agents/comparator.md",
    "skill-creator/agents/analyzer.md",
    "skill-creator/assets/eval_review.html",
    "skill-creator/eval-viewer/generate_review.py",
    "skill-creator/eval-viewer/viewer.html",
    "skill-creator/references/schemas.md",
    "skill-creator/scripts/aggregate_benchmark.py",
    "skill-creator/scripts/generate_report.py",
    "skill-creator/scripts/improve_description.py",
    "skill-creator/scripts/package_skill.py",
    "skill-creator/scripts/quick_validate.py",
    "skill-creator/scripts/run_eval.py",
    "skill-creator/scripts/run_loop.py",
    "skill-creator/scripts/utils.py",
    "rushdino-cli/SKILL.md",
];

macro_rules! embedded {
    ($($path:literal,)*) => {
        &[$(($path, include_str!(concat!("skills/", $path))),)*]
    };
}

/// Skill files built into the binary, installed before any network sync so
/// they are available on the first turn and offline. `(relative path, content)`.
pub const EMBEDDED_SKILL_FILES: &[(&str, &str)] = embedded![
    "NOTICE.md",
    "workflow-orchestration/SKILL.md",
    "workflow-orchestration/references/graph.md",
    "agent-cli/SKILL.md",
    "agent-generator/SKILL.md",
    "image-generator/SKILL.md",
    "image-generator/evals/suite.json",
    "avatar/SKILL.md",
    "avatar/evals/suite.json",
    "avatar/references/temperament.md",
    "avatar/references/body-kit.md",
    "avatar/references/motion.md",
    "avatar/scripts/anatomy_check.mjs",
    "code-review/SKILL.md",
    "code-review/evals/suite.json",
    "codebase-design/SKILL.md",
    "codebase-design/evals/suite.json",
    "diagnosing-bugs/SKILL.md",
    "diagnosing-bugs/evals/suite.json",
    "handoff/SKILL.md",
    "handoff/evals/suite.json",
    "implement/SKILL.md",
    "implement/evals/suite.json",
    "library-research/SKILL.md",
    "library-research/evals/suite.json",
    "project-glossary/SKILL.md",
    "project-glossary/evals/suite.json",
    "prototype/SKILL.md",
    "prototype/evals/suite.json",
    "resolving-merge-conflicts/SKILL.md",
    "resolving-merge-conflicts/evals/suite.json",
    "retro/SKILL.md",
    "retro/evals/suite.json",
    "setup-project-docs/SKILL.md",
    "setup-project-docs/domain.md",
    "setup-project-docs/evals/suite.json",
    "spec-authoring/SKILL.md",
    "spec-authoring/evals/suite.json",
    "spec-bootstrap/SKILL.md",
    "spec-bootstrap/evals/suite.json",
    "spec-grilling/SKILL.md",
    "spec-grilling/evals/suite.json",
    "spec-verification/SKILL.md",
    "spec-verification/evals/suite.json",
    "team-coordination/SKILL.md",
    "testing/SKILL.md",
    "testing/evals/suite.json",
    "triage/SKILL.md",
    "triage/evals/suite.json",
    "writing/SKILL.md",
    "writing/evals/suite.json",
];

/// Embedded skills that ship a Suite at `<name>/evals/suite.json`.
pub const SUITE_SKILLS: &[&str] = &[
    "image-generator",
    "avatar",
    "code-review",
    "codebase-design",
    "diagnosing-bugs",
    "handoff",
    "implement",
    "library-research",
    "project-glossary",
    "prototype",
    "resolving-merge-conflicts",
    "retro",
    "setup-project-docs",
    "spec-authoring",
    "spec-bootstrap",
    "spec-grilling",
    "spec-verification",
    "testing",
    "triage",
    "writing",
];

pub const WORKFLOW_ORCHESTRATION_SKILL: &str =
    include_str!("skills/workflow-orchestration/SKILL.md");

/// The embedded Suite of skill `name`, as `{description, inputs}` JSON.
pub fn embedded_suite(name: &str) -> Option<&'static str> {
    let path = format!("{name}/evals/suite.json");
    EMBEDDED_SKILL_FILES
        .iter()
        .find(|(p, _)| *p == path)
        .map(|(_, content)| *content)
}

/// Whether `name` is a skill RushDino ships, embedded or synced.
pub fn is_bundled(name: &str) -> bool {
    EMBEDDED_SKILL_FILES
        .iter()
        .map(|(path, _)| *path)
        .chain(SKILL_PATHS.iter().copied())
        .any(|path| path.split('/').next() == Some(name))
}
