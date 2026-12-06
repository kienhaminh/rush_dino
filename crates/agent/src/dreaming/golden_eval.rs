//! Declarative Golden Eval Suite parser, deterministic case scorer, and paired A/B
//! promotion gate (docs/research/self-improving-bots.md, Section 5).

use std::{
    collections::{BTreeMap, HashSet},
    fmt::Write as _,
    path::Path,
};

use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GoldenSuite {
    pub suite: SuiteMeta,
    #[serde(default)]
    pub cases: Vec<GoldenCase>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SuiteMeta {
    pub skill: String,
    #[serde(default)]
    pub target_bot: Option<String>,
    #[serde(default = "default_min_trials")]
    pub min_trials: usize,
    #[serde(default = "default_max_budget_usd")]
    pub max_budget_usd: f64,
}

fn default_min_trials() -> usize {
    1
}

fn default_max_budget_usd() -> f64 {
    1.0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CaseKind {
    Core,
    Holdout,
    NearMiss,
    Invariant,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GoldenCase {
    pub id: String,
    pub kind: CaseKind,
    #[serde(default)]
    pub setup_files: BTreeMap<String, String>,
    pub prompt: String,
    #[serde(default)]
    pub assertions: CaseAssertions,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct CaseAssertions {
    pub must_load_skill: Option<String>,
    pub forbid_skill_load: Option<String>,
    pub files_exist: Vec<String>,
    pub file_contains: BTreeMap<String, Vec<String>>,
    pub file_forbids: BTreeMap<String, Vec<String>>,
    pub must_call_tools: Vec<String>,
    pub forbid_tools: Vec<String>,
    pub shell_checks: Vec<String>,
    pub rubric: Option<String>,
}

impl GoldenSuite {
    pub fn from_toml(raw: &str) -> Result<Self> {
        let parsed: Self = toml::from_str(raw)
            .map_err(|e| AppError::Validation(format!("invalid golden eval TOML: {e}")))?;
        parsed.validate()?;
        Ok(parsed)
    }

    pub fn validate(&self) -> Result<()> {
        if self.suite.skill.trim().is_empty() {
            return Err(AppError::Validation(
                "golden suite.skill cannot be empty".into(),
            ));
        }
        if self.suite.min_trials == 0 {
            return Err(AppError::Validation(
                "golden suite.min_trials must be >= 1".into(),
            ));
        }
        if !self.suite.max_budget_usd.is_finite() || self.suite.max_budget_usd <= 0.0 {
            return Err(AppError::Validation(
                "golden suite.max_budget_usd must be positive and finite".into(),
            ));
        }
        if self.cases.is_empty() {
            return Err(AppError::Validation(
                "golden suite must define at least one case".into(),
            ));
        }
        let mut ids = HashSet::new();
        for case in &self.cases {
            let id = case.id.trim();
            if id.is_empty() {
                return Err(AppError::Validation("case.id cannot be empty".into()));
            }
            if !ids.insert(id.to_owned()) {
                return Err(AppError::Validation(format!(
                    "duplicate golden case id: {id}"
                )));
            }
            if case.prompt.trim().is_empty() {
                return Err(AppError::Validation(format!(
                    "case {id} prompt cannot be empty"
                )));
            }
            for rel in case
                .setup_files
                .keys()
                .chain(case.assertions.files_exist.iter())
                .chain(case.assertions.file_contains.keys())
                .chain(case.assertions.file_forbids.keys())
            {
                if Path::new(rel).is_absolute() || rel.contains("..") {
                    return Err(AppError::Validation(format!(
                        "case {id} references unsafe relative path: {rel}"
                    )));
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrialObservation {
    pub ended_cleanly: bool,
    pub loaded_skills: Vec<String>,
    pub called_tools: Vec<String>,
    pub workspace_files: BTreeMap<String, String>,
    pub shell_check_failures: Vec<String>,
    pub skill_sha256_before: String,
    pub skill_sha256_after: String,
    pub cost_usd: f64,
    pub wall_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaseResult {
    pub case_id: String,
    pub kind: CaseKind,
    pub trial: usize,
    pub passed: bool,
    pub skill_unchanged: bool,
    pub failures: Vec<String>,
    pub cost_usd: f64,
    pub wall_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryStats {
    pub passed: usize,
    pub total: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArmSummary {
    pub arm: String,
    pub total_passed: usize,
    pub total_cases: usize,
    pub all_skills_unchanged: bool,
    pub total_cost_usd: f64,
    pub total_wall_ms: u64,
    pub by_kind: BTreeMap<CaseKind, CategoryStats>,
    pub results: Vec<CaseResult>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromotionVerdict {
    pub promoted: bool,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Scorecard {
    pub skill: String,
    pub baseline: ArmSummary,
    pub candidate: ArmSummary,
    pub verdict: PromotionVerdict,
}

/// Evaluates deterministic golden assertions against one recorded trial observation.
pub fn evaluate_trial(case: &GoldenCase, trial: usize, obs: &TrialObservation) -> CaseResult {
    let mut failures = Vec::new();
    if !obs.ended_cleanly {
        failures.push("turn did not finish with a clean reply".to_owned());
    }
    let skill_unchanged = !obs.skill_sha256_before.is_empty()
        && obs.skill_sha256_before == obs.skill_sha256_after;
    if !skill_unchanged {
        failures.push("skill file sha256 changed during trial".to_owned());
    }
    if let Some(req_skill) = case.assertions.must_load_skill.as_deref() {
        if !obs
            .loaded_skills
            .iter()
            .any(|loaded| loaded == req_skill)
        {
            failures.push(format!("expected skill `{req_skill}` to be loaded"));
        }
    }
    if let Some(forbid_skill) = case.assertions.forbid_skill_load.as_deref() {
        if obs
            .loaded_skills
            .iter()
            .any(|loaded| loaded == forbid_skill)
        {
            failures.push(format!("forbidden skill `{forbid_skill}` was loaded"));
        }
    }
    for tool in &case.assertions.must_call_tools {
        if !obs.called_tools.iter().any(|t| t == tool) {
            failures.push(format!("expected tool `{tool}` was not called"));
        }
    }
    for tool in &case.assertions.forbid_tools {
        if obs.called_tools.iter().any(|t| t == tool) {
            failures.push(format!("forbidden tool `{tool}` was called"));
        }
    }
    for file in &case.assertions.files_exist {
        if !obs.workspace_files.contains_key(file) {
            failures.push(format!("missing expected output file `{file}`"));
        }
    }
    for (file, needles) in &case.assertions.file_contains {
        match obs.workspace_files.get(file) {
            None => failures.push(format!("missing file `{file}` for file_contains")),
            Some(body) => {
                let lower = body.to_lowercase();
                for needle in needles {
                    if !lower.contains(&needle.to_lowercase()) {
                        failures.push(format!("file `{file}` missing required `{needle}`"));
                    }
                }
            }
        }
    }
    for (file, needles) in &case.assertions.file_forbids {
        if let Some(body) = obs.workspace_files.get(file) {
            let lower = body.to_lowercase();
            for needle in needles {
                if lower.contains(&needle.to_lowercase()) {
                    failures.push(format!("file `{file}` contains forbidden `{needle}`"));
                }
            }
        }
    }
    for check_err in &obs.shell_check_failures {
        failures.push(format!("shell_check failed: {check_err}"));
    }

    CaseResult {
        case_id: case.id.clone(),
        kind: case.kind,
        trial,
        passed: failures.is_empty(),
        skill_unchanged,
        failures,
        cost_usd: obs.cost_usd,
        wall_ms: obs.wall_ms,
    }
}

pub fn summarize_arm(
    arm: &str,
    results: Vec<CaseResult>,
    total_cost_usd: f64,
    total_wall_ms: u64,
) -> ArmSummary {
    let mut by_kind: BTreeMap<CaseKind, CategoryStats> = BTreeMap::new();
    let mut total_passed = 0usize;
    let mut all_skills_unchanged = true;
    for res in &results {
        if res.passed {
            total_passed += 1;
        }
        if !res.skill_unchanged {
            all_skills_unchanged = false;
        }
        let stats = by_kind.entry(res.kind).or_insert(CategoryStats {
            passed: 0,
            total: 0,
        });
        stats.total += 1;
        if res.passed {
            stats.passed += 1;
        }
    }
    ArmSummary {
        arm: arm.to_owned(),
        total_passed,
        total_cases: results.len(),
        all_skills_unchanged,
        total_cost_usd,
        total_wall_ms,
        by_kind,
        results,
    }
}

/// Evaluates the Section 5.4 paired A/B promotion gate.
pub fn evaluate_promotion_gate(
    suite: &GoldenSuite,
    baseline: &ArmSummary,
    candidate: &ArmSummary,
    allow_parity_refactor: bool,
) -> PromotionVerdict {
    let mut reasons = Vec::new();
    if !baseline.all_skills_unchanged || !candidate.all_skills_unchanged {
        reasons.push("skill file sha256 mutated during evaluation".to_owned());
    }
    if candidate.total_cost_usd > suite.suite.max_budget_usd {
        reasons.push(format!(
            "candidate cost ${:.4} exceeds suite budget ${:.4}",
            candidate.total_cost_usd, suite.suite.max_budget_usd
        ));
    }

    // Zero regressions on core, near_miss, and invariant cases.
    for kind in [CaseKind::Core, CaseKind::NearMiss, CaseKind::Invariant] {
        let base_pass = baseline.by_kind.get(&kind).map_or(0, |s| s.passed);
        let cand_pass = candidate.by_kind.get(&kind).map_or(0, |s| s.passed);
        if cand_pass < base_pass {
            reasons.push(format!(
                "regression in {kind:?}: candidate passed {cand_pass} < baseline {base_pass}"
            ));
        }
    }
    for base_res in &baseline.results {
        if matches!(
            base_res.kind,
            CaseKind::Core | CaseKind::NearMiss | CaseKind::Invariant
        ) && base_res.passed
        {
            let cand_failed = candidate.results.iter().any(|c| {
                c.case_id == base_res.case_id && c.trial == base_res.trial && !c.passed
            });
            if cand_failed {
                reasons.push(format!(
                    "regression on case `{}` trial {}",
                    base_res.case_id, base_res.trial
                ));
            }
        }
    }

    // Target gain (or parity on explicit refactor) on holdout cases.
    if let Some(base_holdout) = baseline.by_kind.get(&CaseKind::Holdout) {
        let cand_holdout = candidate
            .by_kind
            .get(&CaseKind::Holdout)
            .map_or(0, |s| s.passed);
        if allow_parity_refactor {
            if cand_holdout < base_holdout.passed {
                reasons.push(format!(
                    "holdout regression during refactor: {} < {}",
                    cand_holdout, base_holdout.passed
                ));
            }
        } else if cand_holdout <= base_holdout.passed {
            reasons.push(format!(
                "holdout did not strictly improve (baseline {}, candidate {})",
                base_holdout.passed, cand_holdout
            ));
        }
    }

    PromotionVerdict {
        promoted: reasons.is_empty(),
        reasons,
    }
}

impl Scorecard {
    pub fn render_markdown(&self) -> String {
        let mut md = String::new();
        writeln!(md, "# Golden Eval Scorecard: `{}`\n", self.skill).ok();
        writeln!(
            md,
            "- **Gate verdict**: {}",
            if self.verdict.promoted {
                "PASS (eligible for operator Apply)"
            } else {
                "HOLD (gate criteria not met)"
            }
        )
        .ok();
        writeln!(
            md,
            "- **Baseline**: {}/{} passed (${:.4}, {} ms)",
            self.baseline.total_passed,
            self.baseline.total_cases,
            self.baseline.total_cost_usd,
            self.baseline.total_wall_ms
        )
        .ok();
        writeln!(
            md,
            "- **Candidate**: {}/{} passed (${:.4}, {} ms)",
            self.candidate.total_passed,
            self.candidate.total_cases,
            self.candidate.total_cost_usd,
            self.candidate.total_wall_ms
        )
        .ok();
        if !self.verdict.reasons.is_empty() {
            writeln!(md, "\n## Gate Reasons").ok();
            for reason in &self.verdict.reasons {
                writeln!(md, "- {reason}").ok();
            }
        }
        md
    }
}

pub fn redact_secrets(text: &str, secrets: &[String]) -> String {
    let mut out = text.to_owned();
    for secret in secrets {
        if !secret.is_empty() {
            out = out.replace(secret, "[redacted]");
        }
    }
    out
}

#[cfg(test)]
#[path = "golden_eval_tests.rs"]
mod tests;
