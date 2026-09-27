/// Relative paths of remotely synced bundled skill files (relative to `~/.rushdino/skills/`).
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
    "image-generator/SKILL.md",
    "rushdino-cli/SKILL.md",
];

/// A core skill embedded in the binary so first-turn plan guidance is
/// available before any background asset download completes.
pub const PLAN_ORCHESTRATION_SKILL_PATH: &str = "plan-orchestration/SKILL.md";
pub const PLAN_ORCHESTRATION_SKILL: &str = include_str!("skills/plan-orchestration/SKILL.md");

/// Core skill for creating tailored dinosaur members in the current herd.
pub const AGENT_GENERATOR_SKILL_PATH: &str = "agent-generator/SKILL.md";
pub const AGENT_GENERATOR_SKILL: &str = include_str!("skills/agent-generator/SKILL.md");
