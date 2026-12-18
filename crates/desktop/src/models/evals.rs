//! Models for Settings › Evals & System Hill-Climbing Tuning.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EvalSuiteItem {
    pub id: String,
    pub name: String,
    pub format: String,
    pub raw_text: String,
    pub target_bot: Option<String>,
    pub target_surface: String,
    pub skill: Option<String>,
    pub case_count: i64,
    pub core_count: i64,
    pub holdout_count: i64,
    pub near_miss_count: i64,
    pub invariant_count: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EvalTemplateItem {
    pub id: String,
    pub name: String,
    pub description: String,
    pub format: String,
    pub filename: String,
    pub raw_text: String,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EvalModelOption {
    pub id: String,
    pub label: String,
    pub input_per_1m: Option<f64>,
    pub output_per_1m: Option<f64>,
    pub priced: bool,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EvalModelsResponse {
    pub provider_label: String,
    pub default_model: String,
    pub models: Vec<EvalModelOption>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EvalEstimateRequest {
    pub suite_id: String,
    pub max_iterations: usize,
    pub trials_per_case: usize,
    pub max_delegations_per_case: usize,
    pub rubric_judge_enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub execution_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub judge_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub optimizer_model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EvalEstimateResponse {
    pub baseline_est_usd: f64,
    pub max_hill_climb_est_usd: f64,
    pub baseline_est_tokens: u64,
    pub max_hill_climb_est_tokens: u64,
    pub unpriced_roles: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EvalRunSummary {
    pub id: String,
    pub suite_id: String,
    pub suite_name: String,
    pub target_bot: String,
    pub target_surface: String,
    pub skill: Option<String>,
    pub mode: String,
    pub status: String,
    pub config_json: String,
    pub current_iteration: i64,
    pub max_iterations: i64,
    pub baseline_score: Option<f64>,
    pub best_score: Option<f64>,
    pub best_iteration: Option<i64>,
    pub total_cost_usd: f64,
    pub bot_cost_usd: f64,
    pub judge_cost_usd: f64,
    pub optimizer_cost_usd: f64,
    pub total_tokens: i64,
    pub diagnosis: Vec<String>,
    pub error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EvalCaseResultItem {
    pub case_id: String,
    pub kind: String,
    pub trial: usize,
    pub passed: bool,
    pub deterministic_passed: bool,
    pub rubric_score: Option<f64>,
    pub rubric_reason: Option<String>,
    pub score: f64,
    pub skill_unchanged: bool,
    pub failures: Vec<String>,
    pub cost_usd: f64,
    pub wall_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DelegationHopItem {
    pub case_id: String,
    pub from_bot: String,
    pub to_bot: String,
    pub kind: String,
    pub brief_excerpt: String,
    pub reply_excerpt: String,
    pub called_tools: Vec<String>,
    pub total_tokens: u64,
    pub cost_usd: f64,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EvalIterationItem {
    pub id: String,
    pub run_id: String,
    pub iteration: i64,
    pub status: String,
    pub target_bot: String,
    pub target_surface: String,
    pub target_skill: Option<String>,
    pub candidate_text: String,
    pub diff_text: String,
    pub rationale: String,
    pub pruned_summary: String,
    pub guard_errors: Vec<String>,
    pub tier1_score: Option<f64>,
    pub holdout_score: Option<f64>,
    pub overall_score: Option<f64>,
    pub passed_count: i64,
    pub total_count: i64,
    pub results: Vec<EvalCaseResultItem>,
    pub verdict_reasons: Vec<String>,
    pub delegation_traces: Vec<DelegationHopItem>,
    pub cost_usd: f64,
    pub wall_ms: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EvalRunDetail {
    pub run: EvalRunSummary,
    pub iterations: Vec<EvalIterationItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EvalPromptVersionItem {
    pub id: String,
    pub run_id: String,
    pub iteration: i64,
    pub target_bot: String,
    pub target_surface: String,
    pub skill: Option<String>,
    pub bundle_id: Option<String>,
    pub before_text: String,
    pub after_text: String,
    pub before_hash: String,
    pub after_hash: String,
    pub applied_at: String,
    pub rolled_back_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartEvalRunRequest {
    pub suite_id: String,
    pub mode: String,
    pub max_iterations: usize,
    pub trials_per_case: usize,
    pub max_budget_usd: f64,
    pub max_total_tokens: u64,
    pub max_delegations_per_case: usize,
    pub patience: usize,
    pub rubric_judge_enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub execution_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub judge_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub optimizer_model: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct EvalSuitesEnvelope {
    pub suites: Vec<EvalSuiteItem>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct EvalTemplatesEnvelope {
    pub templates: Vec<EvalTemplateItem>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct EvalRunsEnvelope {
    pub runs: Vec<EvalRunSummary>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct EvalVersionsEnvelope {
    pub versions: Vec<EvalPromptVersionItem>,
}
