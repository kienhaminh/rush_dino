//! Durable SQLite store for imported eval suites, hill-climb tuning runs, per-iteration
//! trajectories, and applied prompt/skill snapshots for 1-click rollback.

use chrono::Utc;
use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqlitePool};
use uuid::Uuid;

use crate::golden_eval::{
    CaseKind, CaseResult, DelegationHop, GoldenSuite, SuiteFormat, TargetSurface,
};

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct EvalSuiteRecord {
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HillClimbConfig {
    pub mode: String,
    pub max_iterations: usize,
    pub trials_per_case: usize,
    pub max_budget_usd: f64,
    pub max_total_tokens: u64,
    pub max_delegations_per_case: usize,
    pub max_hops: u8,
    pub patience: usize,
    pub min_delta: f64,
    pub rubric_judge_enabled: bool,
    pub execution_model: Option<String>,
    pub judge_model: Option<String>,
    pub optimizer_model: Option<String>,
}

impl Default for HillClimbConfig {
    fn default() -> Self {
        Self {
            mode: "hill_climb".to_owned(),
            max_iterations: 5,
            trials_per_case: 1,
            max_budget_usd: 2.0,
            max_total_tokens: 500_000,
            max_delegations_per_case: 4,
            max_hops: 2,
            patience: 2,
            min_delta: 0.02,
            rubric_judge_enabled: true,
            execution_model: None,
            judge_model: None,
            optimizer_model: None,
        }
    }
}

#[derive(Debug, Clone, FromRow)]
struct EvalRunRow {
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
    pub diagnosis_json: String,
    pub error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EvalRunRecord {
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

impl From<EvalRunRow> for EvalRunRecord {
    fn from(row: EvalRunRow) -> Self {
        let diagnosis = serde_json::from_str(&row.diagnosis_json).unwrap_or_default();
        Self {
            id: row.id,
            suite_id: row.suite_id,
            suite_name: row.suite_name,
            target_bot: row.target_bot,
            target_surface: row.target_surface,
            skill: row.skill,
            mode: row.mode,
            status: row.status,
            config_json: row.config_json,
            current_iteration: row.current_iteration,
            max_iterations: row.max_iterations,
            baseline_score: row.baseline_score,
            best_score: row.best_score,
            best_iteration: row.best_iteration,
            total_cost_usd: row.total_cost_usd,
            bot_cost_usd: row.bot_cost_usd,
            judge_cost_usd: row.judge_cost_usd,
            optimizer_cost_usd: row.optimizer_cost_usd,
            total_tokens: row.total_tokens,
            diagnosis,
            error: row.error,
            created_at: row.created_at,
            updated_at: row.updated_at,
            finished_at: row.finished_at,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct EvalIterationRow {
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
    pub guard_errors_json: String,
    pub tier1_score: Option<f64>,
    pub holdout_score: Option<f64>,
    pub overall_score: Option<f64>,
    pub passed_count: i64,
    pub total_count: i64,
    pub results_json: String,
    pub verdict_reasons_json: String,
    pub delegation_traces_json: String,
    pub cost_usd: f64,
    pub wall_ms: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EvalIterationRecord {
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
    pub results: Vec<CaseResult>,
    pub verdict_reasons: Vec<String>,
    pub delegation_traces: Vec<DelegationHop>,
    pub cost_usd: f64,
    pub wall_ms: i64,
    pub created_at: String,
}

impl From<EvalIterationRow> for EvalIterationRecord {
    fn from(row: EvalIterationRow) -> Self {
        let guard_errors = serde_json::from_str(&row.guard_errors_json).unwrap_or_default();
        let results = serde_json::from_str(&row.results_json).unwrap_or_default();
        let verdict_reasons = serde_json::from_str(&row.verdict_reasons_json).unwrap_or_default();
        let delegation_traces =
            serde_json::from_str(&row.delegation_traces_json).unwrap_or_default();
        Self {
            id: row.id,
            run_id: row.run_id,
            iteration: row.iteration,
            status: row.status,
            target_bot: row.target_bot,
            target_surface: row.target_surface,
            target_skill: row.target_skill,
            candidate_text: row.candidate_text,
            diff_text: row.diff_text,
            rationale: row.rationale,
            pruned_summary: row.pruned_summary,
            guard_errors,
            tier1_score: row.tier1_score,
            holdout_score: row.holdout_score,
            overall_score: row.overall_score,
            passed_count: row.passed_count,
            total_count: row.total_count,
            results,
            verdict_reasons,
            delegation_traces,
            cost_usd: row.cost_usd,
            wall_ms: row.wall_ms,
            created_at: row.created_at,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EvalRunDetail {
    pub run: EvalRunRecord,
    pub iterations: Vec<EvalIterationRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct EvalPromptVersionRecord {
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

pub async fn import_suite(
    pool: &SqlitePool,
    suite: &GoldenSuite,
    format: SuiteFormat,
    raw_text: &str,
) -> Result<EvalSuiteRecord> {
    let now = Utc::now().to_rfc3339();
    let id = Uuid::new_v4().to_string();
    let name = suite.suite.name.trim().to_owned();
    let surface = suite.suite.effective_surface();
    let skill = suite.suite.skill_name().map(str::to_owned);
    let core_count = suite
        .cases
        .iter()
        .filter(|c| c.kind == CaseKind::Core)
        .count() as i64;
    let holdout_count = suite
        .cases
        .iter()
        .filter(|c| c.kind == CaseKind::Holdout)
        .count() as i64;
    let near_miss_count = suite
        .cases
        .iter()
        .filter(|c| c.kind == CaseKind::NearMiss)
        .count() as i64;
    let invariant_count = suite
        .cases
        .iter()
        .filter(|c| c.kind == CaseKind::Invariant)
        .count() as i64;
    let case_count = suite.cases.len() as i64;

    sqlx::query(
        "INSERT INTO eval_suites (id, name, format, raw_text, target_bot, target_surface, skill, \
         case_count, core_count, holdout_count, near_miss_count, invariant_count, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?13)",
    )
    .bind(&id)
    .bind(&name)
    .bind(format.as_str())
    .bind(raw_text)
    .bind(None::<&str>)
    .bind(surface.as_str())
    .bind(skill.as_deref())
    .bind(case_count)
    .bind(core_count)
    .bind(holdout_count)
    .bind(near_miss_count)
    .bind(invariant_count)
    .bind(&now)
    .execute(pool)
    .await?;

    get_suite(pool, &id).await
}

pub async fn list_suites(pool: &SqlitePool) -> Result<Vec<EvalSuiteRecord>> {
    Ok(sqlx::query_as::<_, EvalSuiteRecord>(
        "SELECT * FROM eval_suites ORDER BY updated_at DESC, id DESC",
    )
    .fetch_all(pool)
    .await?)
}

pub async fn get_suite(pool: &SqlitePool, id: &str) -> Result<EvalSuiteRecord> {
    sqlx::query_as::<_, EvalSuiteRecord>("SELECT * FROM eval_suites WHERE id = ?1")
        .bind(id)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("eval suite {id}")))
}

pub async fn delete_suite(pool: &SqlitePool, id: &str) -> Result<()> {
    let res = sqlx::query("DELETE FROM eval_suites WHERE id = ?1")
        .bind(id)
        .execute(pool)
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound(format!("eval suite {id}")));
    }
    Ok(())
}

pub async fn create_run(
    pool: &SqlitePool,
    suite: &EvalSuiteRecord,
    target_bot: &str,
    surface: TargetSurface,
    skill: Option<&str>,
    config: &HillClimbConfig,
) -> Result<EvalRunRecord> {
    let id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    let config_json = serde_json::to_string(config).map_err(|e| AppError::Agent(e.to_string()))?;
    let max_iterations = i64::try_from(config.max_iterations).unwrap_or(5);
    sqlx::query(
        "INSERT INTO eval_runs (id, suite_id, suite_name, target_bot, target_surface, skill, mode, \
         status, config_json, current_iteration, max_iterations, total_cost_usd, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'running', ?8, 0, ?9, 0.0, ?10, ?10)",
    )
    .bind(&id)
    .bind(&suite.id)
    .bind(&suite.name)
    .bind(target_bot)
    .bind(surface.as_str())
    .bind(skill)
    .bind(&config.mode)
    .bind(&config_json)
    .bind(max_iterations)
    .bind(&now)
    .execute(pool)
    .await?;

    get_run(pool, &id).await
}

pub async fn get_run(pool: &SqlitePool, id: &str) -> Result<EvalRunRecord> {
    sqlx::query_as::<_, EvalRunRow>("SELECT * FROM eval_runs WHERE id = ?1")
        .bind(id)
        .fetch_optional(pool)
        .await?
        .map(Into::into)
        .ok_or_else(|| AppError::NotFound(format!("eval run {id}")))
}

pub async fn list_runs(pool: &SqlitePool, limit: i64) -> Result<Vec<EvalRunRecord>> {
    let rows = sqlx::query_as::<_, EvalRunRow>(
        "SELECT * FROM eval_runs ORDER BY created_at DESC, id DESC LIMIT ?1",
    )
    .bind(limit.clamp(1, 200))
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

pub async fn get_run_detail(pool: &SqlitePool, id: &str) -> Result<EvalRunDetail> {
    let run = get_run(pool, id).await?;
    let rows = sqlx::query_as::<_, EvalIterationRow>(
        "SELECT * FROM eval_iterations WHERE run_id = ?1 ORDER BY iteration ASC, created_at ASC",
    )
    .bind(id)
    .fetch_all(pool)
    .await?;
    let iterations = rows.into_iter().map(Into::into).collect();
    Ok(EvalRunDetail { run, iterations })
}

#[allow(clippy::too_many_arguments)]
pub async fn record_iteration(
    pool: &SqlitePool,
    run_id: &str,
    iteration: i64,
    status: &str,
    target_bot: &str,
    target_surface: &str,
    target_skill: Option<&str>,
    candidate_text: &str,
    diff_text: &str,
    rationale: &str,
    pruned_summary: &str,
    guard_errors: &[String],
    tier1_score: Option<f64>,
    holdout_score: Option<f64>,
    overall_score: Option<f64>,
    results: &[CaseResult],
    verdict_reasons: &[String],
    delegation_traces: &[DelegationHop],
    cost_usd: f64,
    wall_ms: u64,
) -> Result<EvalIterationRecord> {
    let id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    let passed_count = i64::try_from(results.iter().filter(|r| r.passed).count()).unwrap_or(0);
    let total_count = i64::try_from(results.len()).unwrap_or(0);
    let guard_errors_json =
        serde_json::to_string(guard_errors).map_err(|e| AppError::Agent(e.to_string()))?;
    let results_json =
        serde_json::to_string(results).map_err(|e| AppError::Agent(e.to_string()))?;
    let verdict_reasons_json =
        serde_json::to_string(verdict_reasons).map_err(|e| AppError::Agent(e.to_string()))?;
    let delegation_traces_json =
        serde_json::to_string(delegation_traces).map_err(|e| AppError::Agent(e.to_string()))?;
    let wall_ms_i64 = i64::try_from(wall_ms).unwrap_or(i64::MAX);

    sqlx::query(
        "INSERT INTO eval_iterations (id, run_id, iteration, status, target_bot, target_surface, target_skill, \
         candidate_text, diff_text, rationale, pruned_summary, guard_errors_json, tier1_score, holdout_score, \
         overall_score, passed_count, total_count, results_json, verdict_reasons_json, delegation_traces_json, \
         cost_usd, wall_ms, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23)",
    )
    .bind(&id)
    .bind(run_id)
    .bind(iteration)
    .bind(status)
    .bind(target_bot)
    .bind(target_surface)
    .bind(target_skill)
    .bind(candidate_text)
    .bind(diff_text)
    .bind(rationale)
    .bind(pruned_summary)
    .bind(&guard_errors_json)
    .bind(tier1_score)
    .bind(holdout_score)
    .bind(overall_score)
    .bind(passed_count)
    .bind(total_count)
    .bind(&results_json)
    .bind(&verdict_reasons_json)
    .bind(&delegation_traces_json)
    .bind(cost_usd)
    .bind(wall_ms_i64)
    .bind(&now)
    .execute(pool)
    .await?;

    let row = sqlx::query_as::<_, EvalIterationRow>("SELECT * FROM eval_iterations WHERE id = ?1")
        .bind(&id)
        .fetch_one(pool)
        .await?;
    Ok(row.into())
}

#[allow(clippy::too_many_arguments)]
pub async fn update_run_progress(
    pool: &SqlitePool,
    run_id: &str,
    current_iteration: i64,
    baseline_score: Option<f64>,
    best_score: Option<f64>,
    best_iteration: Option<i64>,
    total_cost_usd: f64,
) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "UPDATE eval_runs SET current_iteration = ?2, baseline_score = COALESCE(?3, baseline_score), \
         best_score = COALESCE(?4, best_score), best_iteration = COALESCE(?5, best_iteration), \
         total_cost_usd = ?6, updated_at = ?7 WHERE id = ?1",
    )
    .bind(run_id)
    .bind(current_iteration)
    .bind(baseline_score)
    .bind(best_score)
    .bind(best_iteration)
    .bind(total_cost_usd)
    .bind(&now)
    .execute(pool)
    .await?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub async fn update_run_costs_and_diagnosis(
    pool: &SqlitePool,
    run_id: &str,
    bot_cost_usd: f64,
    judge_cost_usd: f64,
    optimizer_cost_usd: f64,
    total_cost_usd: f64,
    total_tokens: u64,
    diagnosis: Option<&[String]>,
) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    let total_tokens_i64 = i64::try_from(total_tokens).unwrap_or(i64::MAX);
    let diagnosis_json = diagnosis
        .map(serde_json::to_string)
        .transpose()
        .map_err(|e| AppError::Agent(e.to_string()))?;
    sqlx::query(
        "UPDATE eval_runs SET bot_cost_usd = ?2, judge_cost_usd = ?3, optimizer_cost_usd = ?4, \
         total_cost_usd = ?5, total_tokens = ?6, diagnosis_json = COALESCE(?7, diagnosis_json), \
         updated_at = ?8 WHERE id = ?1",
    )
    .bind(run_id)
    .bind(bot_cost_usd)
    .bind(judge_cost_usd)
    .bind(optimizer_cost_usd)
    .bind(total_cost_usd)
    .bind(total_tokens_i64)
    .bind(diagnosis_json.as_deref())
    .bind(&now)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn finish_run(
    pool: &SqlitePool,
    run_id: &str,
    status: &str,
    total_cost_usd: f64,
    error: Option<&str>,
) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "UPDATE eval_runs SET status = ?2, total_cost_usd = ?3, error = ?4, updated_at = ?5, \
         finished_at = ?5 WHERE id = ?1",
    )
    .bind(run_id)
    .bind(status)
    .bind(total_cost_usd)
    .bind(error)
    .bind(&now)
    .execute(pool)
    .await?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub async fn insert_prompt_version(
    pool: &SqlitePool,
    run_id: &str,
    iteration: i64,
    target_bot: &str,
    surface: TargetSurface,
    skill: Option<&str>,
    bundle_id: Option<&str>,
    before_text: &str,
    after_text: &str,
    before_hash: &str,
    after_hash: &str,
) -> Result<EvalPromptVersionRecord> {
    let id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT INTO eval_prompt_versions (id, run_id, iteration, target_bot, target_surface, skill, \
         bundle_id, before_text, after_text, before_hash, after_hash, applied_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
    )
    .bind(&id)
    .bind(run_id)
    .bind(iteration)
    .bind(target_bot)
    .bind(surface.as_str())
    .bind(skill)
    .bind(bundle_id)
    .bind(before_text)
    .bind(after_text)
    .bind(before_hash)
    .bind(after_hash)
    .bind(&now)
    .execute(pool)
    .await?;

    get_prompt_version(pool, &id).await
}

pub async fn list_versions_by_bundle(
    pool: &SqlitePool,
    bundle_id: &str,
) -> Result<Vec<EvalPromptVersionRecord>> {
    Ok(sqlx::query_as::<_, EvalPromptVersionRecord>(
        "SELECT * FROM eval_prompt_versions WHERE bundle_id = ?1 ORDER BY iteration ASC, applied_at ASC",
    )
    .bind(bundle_id)
    .fetch_all(pool)
    .await?)
}

pub async fn get_prompt_version(pool: &SqlitePool, id: &str) -> Result<EvalPromptVersionRecord> {
    sqlx::query_as::<_, EvalPromptVersionRecord>("SELECT * FROM eval_prompt_versions WHERE id = ?1")
        .bind(id)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("eval prompt version {id}")))
}

pub async fn list_prompt_versions(
    pool: &SqlitePool,
    limit: i64,
) -> Result<Vec<EvalPromptVersionRecord>> {
    Ok(sqlx::query_as::<_, EvalPromptVersionRecord>(
        "SELECT * FROM eval_prompt_versions ORDER BY applied_at DESC, id DESC LIMIT ?1",
    )
    .bind(limit.clamp(1, 200))
    .fetch_all(pool)
    .await?)
}

pub async fn mark_version_rolled_back(
    pool: &SqlitePool,
    id: &str,
) -> Result<EvalPromptVersionRecord> {
    let now = Utc::now().to_rfc3339();
    sqlx::query("UPDATE eval_prompt_versions SET rolled_back_at = ?2 WHERE id = ?1")
        .bind(id)
        .bind(&now)
        .execute(pool)
        .await?;
    get_prompt_version(pool, id).await
}

#[cfg(test)]
#[path = "eval_store_tests.rs"]
mod tests;
