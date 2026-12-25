//! System-level Hill-Climbing evaluation & optimization orchestrator (`Settings › Evals`).
//! Always enters through the Main bot (default display name `Dino`), snapshots the live team roster & skills
//! in-memory, executes isolated trials with synchronous peer delegation and hard USD/token
//! caps, diagnoses bottlenecks without exposing `holdout` cases, and supports bundle Apply/Rollback.

use std::{
    collections::{BTreeMap, HashSet},
    io::Write as _,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::Instant,
};

use rushdino_agent::{
    teammate_is_data_capable, AgentTemplate, EvalBudgetTracker, EvalCostRole,
    IsolatedEvalTurnRequest, PersistTeammateInput,
};
use rushdino_common::{chat_prompt, digest::sha256_hex, pricing, AppError, Result};
use rushdino_dreaming::{
    eval_store::{
        self, EvalPromptVersionRecord, EvalRunDetail, EvalRunRecord, EvalSuiteRecord,
        HillClimbConfig,
    },
    golden_eval::{
        evaluate_promotion_gate, evaluate_trial_for_surface, starter_templates, summarize_arm,
        ArmSummary, CaseKind, CaseResult, DelegationHop, EvalTemplate, GoldenCase, GoldenSuite,
        SuiteFormat, SurfaceTrialObservation, TargetSurface, TrialObservation,
    },
    prompt_synthesizer::{
        analyze_system_bottleneck, max_chars_for_surface, score_rubric,
        synthesize_candidate_for_diagnosis, unified_diff, SurroundingContext, SynthesisOutcome,
        SystemBottleneckDiagnosis, TabooAttempt, WorkspaceBotOverview,
    },
};
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::{provider_profiles, state::AppState, workspace_services};

const MAX_TOOL_ROUNDS_PER_CASE: usize = 16;

#[derive(Debug, Clone)]
struct WorkspaceSnapshot {
    main_bot: AgentTemplate,
    peers: Vec<AgentTemplate>,
    skills: BTreeMap<String, String>,
}

impl WorkspaceSnapshot {
    fn all_bots(&self) -> Vec<&AgentTemplate> {
        std::iter::once(&self.main_bot)
            .chain(self.peers.iter())
            .collect()
    }

    fn bot_by_id(&self, id: &str) -> Option<&AgentTemplate> {
        if self.main_bot.id == id || self.main_bot.slug == id {
            Some(&self.main_bot)
        } else {
            self.peers.iter().find(|b| b.id == id || b.slug == id)
        }
    }

    fn bot_by_id_mut(&mut self, id: &str) -> Option<&mut AgentTemplate> {
        if self.main_bot.id == id || self.main_bot.slug == id {
            Some(&mut self.main_bot)
        } else {
            self.peers.iter_mut().find(|b| b.id == id || b.slug == id)
        }
    }

    fn roster_overview(&self) -> Vec<WorkspaceBotOverview> {
        self.all_bots()
            .into_iter()
            .map(|b| WorkspaceBotOverview {
                id: b.id.clone(),
                slug: b.slug.clone(),
                display_name: b.display_name.clone(),
                is_main: b.is_main,
                description: b.description.clone(),
            })
            .collect()
    }

    fn installed_skill_names(&self) -> Vec<String> {
        self.skills.keys().cloned().collect()
    }

    fn read_target_text(
        &self,
        bot_id: &str,
        surface: TargetSurface,
        skill: Option<&str>,
    ) -> Result<String> {
        match surface {
            TargetSurface::Skill => {
                let name = skill
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| AppError::Validation("missing skill name".into()))?;
                self.skills
                    .get(name)
                    .cloned()
                    .ok_or_else(|| AppError::NotFound(format!("skill `{name}` not found")))
            }
            TargetSurface::BotPrompt => {
                let bot = self
                    .bot_by_id(bot_id)
                    .ok_or_else(|| AppError::NotFound(format!("bot `{bot_id}` not found")))?;
                Ok(bot.system_prompt.clone())
            }
            TargetSurface::BotRules | TargetSurface::Auto => {
                let bot = self
                    .bot_by_id(bot_id)
                    .ok_or_else(|| AppError::NotFound(format!("bot `{bot_id}` not found")))?;
                Ok(bot.rules.clone().unwrap_or_default())
            }
        }
    }

    fn set_target_text(
        &mut self,
        bot_id: &str,
        surface: TargetSurface,
        skill: Option<&str>,
        new_text: String,
    ) -> Result<()> {
        match surface {
            TargetSurface::Skill => {
                let name = skill
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| AppError::Validation("missing skill name".into()))?;
                self.skills.insert(name.to_owned(), new_text);
                Ok(())
            }
            TargetSurface::BotPrompt => {
                let bot = self
                    .bot_by_id_mut(bot_id)
                    .ok_or_else(|| AppError::NotFound(format!("bot `{bot_id}` not found")))?;
                bot.system_prompt = new_text;
                Ok(())
            }
            TargetSurface::BotRules | TargetSurface::Auto => {
                let bot = self
                    .bot_by_id_mut(bot_id)
                    .ok_or_else(|| AppError::NotFound(format!("bot `{bot_id}` not found")))?;
                bot.rules = Some(new_text);
                Ok(())
            }
        }
    }
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImportSuiteRequest {
    #[serde(default)]
    pub filename: Option<String>,
    pub raw_text: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StartEvalRunRequest {
    pub suite_id: String,
    #[serde(default)]
    pub target_bot: Option<String>,
    #[serde(default)]
    pub target_surface: Option<String>,
    #[serde(default)]
    pub skill: Option<String>,
    #[serde(default = "default_mode")]
    pub mode: String,
    #[serde(default = "default_max_iterations")]
    pub max_iterations: usize,
    #[serde(default = "default_trials_per_case")]
    pub trials_per_case: usize,
    #[serde(default = "default_max_budget_usd")]
    pub max_budget_usd: f64,
    #[serde(default = "default_max_total_tokens")]
    pub max_total_tokens: u64,
    #[serde(default = "default_max_delegations")]
    pub max_delegations_per_case: usize,
    #[serde(default = "default_patience")]
    pub patience: usize,
    #[serde(default = "default_true")]
    pub rubric_judge_enabled: bool,
    #[serde(default)]
    pub execution_model: Option<String>,
    #[serde(default)]
    pub judge_model: Option<String>,
    #[serde(default)]
    pub optimizer_model: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EstimateEvalRunRequest {
    pub suite_id: String,
    #[serde(default = "default_max_iterations")]
    pub max_iterations: usize,
    #[serde(default = "default_trials_per_case")]
    pub trials_per_case: usize,
    #[serde(default = "default_max_delegations")]
    pub max_delegations_per_case: usize,
    #[serde(default = "default_true")]
    pub rubric_judge_enabled: bool,
    #[serde(default)]
    pub execution_model: Option<String>,
    #[serde(default)]
    pub judge_model: Option<String>,
    #[serde(default)]
    pub optimizer_model: Option<String>,
}

fn default_mode() -> String {
    "hill_climb".to_owned()
}
fn default_max_iterations() -> usize {
    5
}
fn default_trials_per_case() -> usize {
    1
}
fn default_max_budget_usd() -> f64 {
    2.0
}
fn default_max_total_tokens() -> u64 {
    500_000
}
fn default_max_delegations() -> usize {
    4
}
fn default_patience() -> usize {
    2
}
fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ApplyEvalRunRequest {
    #[serde(default)]
    pub iteration: Option<i64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EvalModelOption {
    pub id: String,
    pub label: String,
    pub input_per_1m: Option<f64>,
    pub output_per_1m: Option<f64>,
    pub priced: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EvalModelsResponse {
    pub provider_label: String,
    pub default_model: String,
    pub models: Vec<EvalModelOption>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EvalEstimateResponse {
    pub baseline_est_usd: f64,
    pub max_hill_climb_est_usd: f64,
    pub baseline_est_tokens: u64,
    pub max_hill_climb_est_tokens: u64,
    pub unpriced_roles: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EvalSuitesResponse {
    pub suites: Vec<EvalSuiteRecord>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EvalTemplatesResponse {
    pub templates: Vec<EvalTemplate>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EvalRunsResponse {
    pub runs: Vec<EvalRunRecord>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EvalVersionsResponse {
    pub versions: Vec<EvalPromptVersionRecord>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EvalRollbackBundleResponse {
    pub bundle_id: String,
    pub rolled_back: Vec<EvalPromptVersionRecord>,
}

pub fn list_templates() -> EvalTemplatesResponse {
    EvalTemplatesResponse {
        templates: starter_templates(),
    }
}

pub async fn list_eval_models(state: &AppState) -> Result<EvalModelsResponse> {
    let engine = state.engine_opt();
    let status = state.runtime_status();
    let config = state.config();

    let (provider_label, default_model) = match engine.as_ref() {
        Some(eng) => (
            eng.provider().label().to_owned(),
            eng.provider().model().to_owned(),
        ),
        None => (
            status
                .effective_provider_kind
                .as_ref()
                .map(|k| k.display_name().to_owned())
                .unwrap_or_else(|| "default".to_owned()),
            String::new(),
        ),
    };

    let mut raw_models = Vec::new();
    if let Some(profile_id) = status.effective_profile_id.as_deref() {
        if rushdino_common::config::is_cli_profile_id(profile_id) {
            let probe = state.runtime.local_cli_cache().probe(&config.local_clis);
            if let Some((_, list)) = state
                .runtime
                .cli_providers()
                .profile_models(&probe, profile_id, false)
                .await
            {
                raw_models = list;
            }
        } else if let Ok((_, list)) = provider_profiles::load_profile_catalog(&config, profile_id) {
            raw_models = list;
        }
    }
    if raw_models.is_empty() {
        if let Some(kind) = status.effective_provider_kind {
            raw_models = rushdino_providers::catalog::get_static_models(kind);
        }
    }

    let mut seen = HashSet::new();
    let mut models = Vec::new();
    let mut push_model = |id: String, display: Option<String>| {
        let id_trimmed = id.trim().to_owned();
        if id_trimmed.is_empty() || !seen.insert(id_trimmed.clone()) {
            return;
        }
        let price = pricing::lookup(&provider_label, &id_trimmed);
        let label = display
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| id_trimmed.clone());
        models.push(EvalModelOption {
            id: id_trimmed,
            label,
            input_per_1m: price.map(|p| p.input),
            output_per_1m: price.map(|p| p.output),
            priced: price.is_some(),
        });
    };

    if !default_model.is_empty() {
        push_model(default_model.clone(), None);
    }
    for m in raw_models {
        push_model(m.id, m.name);
    }

    Ok(EvalModelsResponse {
        provider_label,
        default_model,
        models,
    })
}

pub async fn estimate_run_cost(
    state: &AppState,
    req: EstimateEvalRunRequest,
) -> Result<EvalEstimateResponse> {
    let suite_rec = eval_store::get_suite(state.pool().as_ref(), &req.suite_id).await?;
    let format = suite_format_from_str(&suite_rec.format)?;
    let suite = GoldenSuite::from_format(&suite_rec.raw_text, format)?;
    let catalog = list_eval_models(state).await?;

    let default_model = catalog.default_model.as_str();
    let exec_m = req
        .execution_model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(default_model);
    let judge_m = req
        .judge_model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(default_model);
    let opt_m = req
        .optimizer_model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(default_model);

    let mut unpriced_roles = Vec::new();
    let mut role_cost = |role: &str, model: &str, in_tok: f64, out_tok: f64| -> f64 {
        if let Some(p) = pricing::lookup(&catalog.provider_label, model) {
            (in_tok * p.input + out_tok * p.output) / 1_000_000.0
        } else {
            unpriced_roles.push(role.to_owned());
            0.0
        }
    };

    let n_cases = suite.cases.len().max(1) as f64;
    let t = req.trials_per_case.clamp(1, 5) as f64;
    let del_factor = 1.0 + 0.5 * (req.max_delegations_per_case.clamp(0, 8) as f64);
    let exec_in_per_trial = 2_400.0 * del_factor;
    let exec_out_per_trial = 650.0 * del_factor;

    let rubric_cases = suite
        .cases
        .iter()
        .filter(|c| {
            c.assertions
                .rubric
                .as_deref()
                .is_some_and(|r| !r.trim().is_empty())
        })
        .count() as f64;

    let base_exec_tokens = n_cases * t * (exec_in_per_trial + exec_out_per_trial);
    let base_judge_tokens = if req.rubric_judge_enabled {
        rubric_cases * t * (1_100.0 + 180.0)
    } else {
        0.0
    };
    let diag_tokens = 2_200.0 + 450.0;

    let base_exec_usd = role_cost(
        "Bot execution",
        exec_m,
        n_cases * t * exec_in_per_trial,
        n_cases * t * exec_out_per_trial,
    );
    let base_judge_usd = if req.rubric_judge_enabled {
        role_cost(
            "Rubric judge",
            judge_m,
            rubric_cases * t * 1_100.0,
            rubric_cases * t * 180.0,
        )
    } else {
        0.0
    };
    let opt_step_usd = role_cost("Prompt optimizer", opt_m, 3_500.0, 1_100.0);
    unpriced_roles.sort();
    unpriced_roles.dedup();

    let baseline_est_usd = base_exec_usd + base_judge_usd + (diag_tokens / 4_600.0) * opt_step_usd;
    let baseline_est_tokens = (base_exec_tokens + base_judge_tokens + diag_tokens).round() as u64;

    let iters = req.max_iterations.clamp(1, 15) as f64;
    let max_hill_climb_est_usd =
        baseline_est_usd + iters * (base_exec_usd + base_judge_usd + opt_step_usd);
    let max_hill_climb_est_tokens = baseline_est_tokens
        .saturating_add((iters * (base_exec_tokens + base_judge_tokens + 4_600.0)).round() as u64);

    Ok(EvalEstimateResponse {
        baseline_est_usd,
        max_hill_climb_est_usd,
        baseline_est_tokens,
        max_hill_climb_est_tokens,
        unpriced_roles,
    })
}

pub async fn list_suites(state: &AppState) -> Result<EvalSuitesResponse> {
    let suites = eval_store::list_suites(state.pool().as_ref()).await?;
    Ok(EvalSuitesResponse { suites })
}

pub async fn import_suite(state: &AppState, req: ImportSuiteRequest) -> Result<EvalSuiteRecord> {
    let (suite, format) =
        GoldenSuite::from_str_with_filename(&req.raw_text, req.filename.as_deref())?;
    eval_store::import_suite(state.pool().as_ref(), &suite, format, &req.raw_text).await
}

pub async fn delete_suite(state: &AppState, id: &str) -> Result<()> {
    eval_store::delete_suite(state.pool().as_ref(), id).await
}

pub async fn list_runs(state: &AppState, limit: i64) -> Result<EvalRunsResponse> {
    let runs = eval_store::list_runs(state.pool().as_ref(), limit).await?;
    Ok(EvalRunsResponse { runs })
}

pub async fn get_run_detail(state: &AppState, id: &str) -> Result<EvalRunDetail> {
    eval_store::get_run_detail(state.pool().as_ref(), id).await
}

pub async fn list_versions(state: &AppState, limit: i64) -> Result<EvalVersionsResponse> {
    let versions = eval_store::list_prompt_versions(state.pool().as_ref(), limit).await?;
    Ok(EvalVersionsResponse { versions })
}

pub async fn stop_run(state: &AppState, run_id: &str) -> Result<EvalRunRecord> {
    let cancel = {
        let map = state.eval_runs_cancel.lock().await;
        map.get(run_id).cloned()
    };
    if let Some(token) = cancel {
        token.cancel();
    } else {
        let run = eval_store::get_run(state.pool().as_ref(), run_id).await?;
        if run.status == "running" {
            eval_store::finish_run(
                state.pool().as_ref(),
                run_id,
                "stopped",
                run.total_cost_usd,
                Some("Stopped by operator"),
            )
            .await?;
        }
    }
    eval_store::get_run(state.pool().as_ref(), run_id).await
}

fn validate_skill_name(skill: &str) -> Result<()> {
    if skill.is_empty()
        || skill.starts_with('.')
        || skill.contains("..")
        || skill.contains(['/', '\\'])
        || skill.chars().any(char::is_control)
    {
        return Err(AppError::Validation(format!(
            "invalid skill name: {skill:?}"
        )));
    }
    Ok(())
}

fn skill_file_path(home: &Path, skill: &str) -> Result<PathBuf> {
    validate_skill_name(skill)?;
    Ok(home.join("skills").join(skill).join("SKILL.md"))
}

fn read_skill_text(home: &Path, skill: &str) -> Result<String> {
    let path = skill_file_path(home, skill)?;
    std::fs::read_to_string(&path).map_err(|_| {
        AppError::NotFound(format!(
            "skill `{skill}` SKILL.md not found at {}",
            path.display()
        ))
    })
}

fn write_skill_text_atomic(home: &Path, skill: &str, text: &str) -> Result<()> {
    let path = skill_file_path(home, skill)?;
    let dir = path
        .parent()
        .ok_or_else(|| AppError::Validation("invalid skill path".into()))?;
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".SKILL.md.tmp.{}", uuid::Uuid::new_v4()));
    let write_res = (|| -> Result<()> {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        if path.exists() {
            std::fs::set_permissions(&tmp, std::fs::metadata(&path)?.permissions())?;
        }
        std::fs::rename(&tmp, &path)?;
        std::fs::File::open(dir)?.sync_all()?;
        Ok(())
    })();
    if write_res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    write_res
}

fn read_installed_skills_map(home: &Path) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let skills_root = home.join("skills");
    let Ok(entries) = std::fs::read_dir(&skills_root) else {
        return map;
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        let file = dir.join("SKILL.md");
        if !dir.is_dir() || !file.is_file() {
            continue;
        }
        if let Some(name) = entry.file_name().to_str() {
            if validate_skill_name(name).is_ok() {
                if let Ok(text) = std::fs::read_to_string(&file) {
                    map.insert(name.to_owned(), text);
                }
            }
        }
    }
    map
}

fn build_workspace_snapshot(
    engine: &rushdino_agent::AgentEngine,
    data_dir: &Path,
) -> WorkspaceSnapshot {
    let all = engine.agent_manager().list();
    let main_bot = all
        .iter()
        .find(|b| b.is_main)
        .cloned()
        .unwrap_or_else(|| engine.agent_manager().get_main());
    let peers = all.into_iter().filter(|b| !b.is_main).collect();
    let skills = read_installed_skills_map(data_dir);
    WorkspaceSnapshot {
        main_bot,
        peers,
        skills,
    }
}

async fn resolve_bot_template(state: &AppState, bot_selector: &str) -> Result<AgentTemplate> {
    let resolved_id = rushdino_common::bot_identity::resolve(&state.pool(), bot_selector).await?;
    let engine = state.engine_opt();
    let bot = match engine.as_ref() {
        Some(engine) => engine.get_agent_template(&resolved_id),
        None => workspace_services::offline_agent_manager(&state.runtime)
            .await?
            .get(&resolved_id),
    }
    .ok_or_else(|| AppError::NotFound(format!("unknown agent: {bot_selector}")))?;
    Ok(bot)
}

fn surface_text_from_bot(
    bot: &AgentTemplate,
    home: &Path,
    surface: TargetSurface,
    skill: Option<&str>,
) -> Result<String> {
    match surface {
        TargetSurface::BotPrompt => Ok(bot.system_prompt.clone()),
        TargetSurface::BotRules | TargetSurface::Auto => Ok(bot.rules.clone().unwrap_or_default()),
        TargetSurface::Skill => {
            let name = skill
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    AppError::Validation("skill name required for skill surface".into())
                })?;
            read_skill_text(home, name)
        }
    }
}

fn suite_format_from_str(raw: &str) -> Result<SuiteFormat> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "toml" => Ok(SuiteFormat::Toml),
        "json" => Ok(SuiteFormat::Json),
        "yaml" | "yml" => Ok(SuiteFormat::Yaml),
        _ => Err(AppError::Validation(format!(
            "unsupported suite format: {raw}"
        ))),
    }
}

pub async fn start_run(state: &AppState, req: StartEvalRunRequest) -> Result<EvalRunRecord> {
    let engine = state.engine()?;
    let suite_rec = eval_store::get_suite(state.pool().as_ref(), &req.suite_id).await?;
    let format = suite_format_from_str(&suite_rec.format)?;
    let suite = GoldenSuite::from_format(&suite_rec.raw_text, format)?;

    let mode = match req.mode.trim() {
        "baseline_only" => "baseline_only".to_owned(),
        _ => "hill_climb".to_owned(),
    };

    let forced_surface = req
        .target_surface
        .as_deref()
        .and_then(TargetSurface::from_str_opt)
        .filter(|s| *s != TargetSurface::Auto)
        .or_else(|| suite.suite.skill_name().map(|_| TargetSurface::Skill));

    let skill_hint = req
        .skill
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| suite.suite.skill_name())
        .map(str::to_owned);
    if forced_surface == Some(TargetSurface::Skill) {
        let sk = skill_hint
            .as_deref()
            .ok_or_else(|| AppError::Validation("skill name required for skill surface".into()))?;
        validate_skill_name(sk)?;
    }

    let snapshot = build_workspace_snapshot(&engine, &state.config().data_dir);
    let entry_bot_id = match req
        .target_bot
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(sel) => resolve_bot_template(state, sel).await?.id,
        None => snapshot.main_bot.id.clone(),
    };

    if !req.max_budget_usd.is_finite() || req.max_budget_usd <= 0.0 {
        return Err(AppError::Validation(
            "maxBudgetUsd must be positive and finite".into(),
        ));
    }

    let clean_opt = |s: Option<String>| s.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty());
    let cfg = HillClimbConfig {
        mode,
        max_iterations: req.max_iterations.clamp(1, 15),
        trials_per_case: req.trials_per_case.clamp(1, 5),
        max_budget_usd: req.max_budget_usd.clamp(0.05, 50.0),
        max_total_tokens: req.max_total_tokens.clamp(10_000, 10_000_000),
        max_delegations_per_case: req.max_delegations_per_case.clamp(0, 8),
        max_hops: 2,
        patience: req.patience.clamp(1, 10),
        min_delta: 0.02,
        rubric_judge_enabled: req.rubric_judge_enabled,
        execution_model: clean_opt(req.execution_model),
        judge_model: clean_opt(req.judge_model),
        optimizer_model: clean_opt(req.optimizer_model),
    };

    let run = eval_store::create_run(
        state.pool().as_ref(),
        &suite_rec,
        &entry_bot_id,
        forced_surface.unwrap_or(TargetSurface::Auto),
        skill_hint.as_deref(),
        &cfg,
    )
    .await?;

    let token = CancellationToken::new();
    {
        let mut map = state.eval_runs_cancel.lock().await;
        map.insert(run.id.clone(), token.clone());
    }

    let state_bg = state.clone();
    let run_id = run.id.clone();
    let budget = Arc::new(EvalBudgetTracker::new(
        cfg.max_budget_usd,
        cfg.max_total_tokens,
    ));

    tokio::spawn(async move {
        let result = run_hill_climb_job(
            state_bg.clone(),
            engine,
            run_id.clone(),
            suite,
            snapshot,
            forced_surface,
            skill_hint,
            cfg,
            token.clone(),
            budget.clone(),
        )
        .await;
        if let Err(err) = result {
            let cost_snap = budget.snapshot();
            let (status, msg) = if token.is_cancelled() {
                ("stopped", Some("Stopped by operator".to_owned()))
            } else if let Some(reason) = cost_snap.exhausted_reason {
                ("completed", Some(reason))
            } else {
                ("failed", Some(err.to_string()))
            };
            let _ = eval_store::update_run_costs_and_diagnosis(
                state_bg.pool().as_ref(),
                &run_id,
                cost_snap.bot_cost_usd,
                cost_snap.judge_cost_usd,
                cost_snap.optimizer_cost_usd,
                cost_snap.total_cost_usd,
                cost_snap.total_tokens,
                None,
            )
            .await;
            let _ = eval_store::finish_run(
                state_bg.pool().as_ref(),
                &run_id,
                status,
                cost_snap.total_cost_usd,
                msg.as_deref(),
            )
            .await;
        }
        state_bg.eval_runs_cancel.lock().await.remove(&run_id);
    });

    Ok(run)
}

fn write_case_setup_files(folder: &Path, setup_files: &BTreeMap<String, String>) -> Result<()> {
    for (rel, content) in setup_files {
        let target = folder.join(rel);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&target, content)?;
    }
    Ok(())
}

fn write_snapshot_skills_dir(snapshot: &WorkspaceSnapshot) -> Result<tempfile::TempDir> {
    let dir = tempfile::tempdir()?;
    for (name, content) in &snapshot.skills {
        let path = dir.path().join(name).join("SKILL.md");
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, content)?;
    }
    Ok(dir)
}

fn read_watched_files(folder: &Path, case: &GoldenCase) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut paths: Vec<&String> = case.assertions.files_exist.iter().collect();
    paths.extend(case.assertions.file_contains.keys());
    paths.extend(case.assertions.file_forbids.keys());
    for rel in paths {
        if let Ok(text) = std::fs::read_to_string(folder.join(rel)) {
            out.insert(rel.clone(), text);
        }
    }
    out
}

fn run_case_shell_checks(folder: &Path, checks: &[String]) -> Vec<String> {
    let mut failures = Vec::new();
    for cmd in checks {
        let output = Command::new("sh")
            .arg("-c")
            .arg(cmd)
            .current_dir(folder)
            .output();
        match output {
            Ok(out) if out.status.success() => {}
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr);
                failures.push(format!("`{cmd}` exited {}: {stderr}", out.status));
            }
            Err(err) => failures.push(format!("`{cmd}` failed to run: {err}")),
        }
    }
    failures
}

#[allow(clippy::too_many_arguments)]
async fn evaluate_case_slice(
    engine: &rushdino_agent::AgentEngine,
    snapshot: &WorkspaceSnapshot,
    check_surface: TargetSurface,
    skill_name: Option<&str>,
    suite: &GoldenSuite,
    cases: &[&GoldenCase],
    cfg: &HillClimbConfig,
    token: &CancellationToken,
    budget: &Arc<EvalBudgetTracker>,
) -> Result<(Vec<CaseResult>, Vec<DelegationHop>, f64, u64)> {
    let mut results = Vec::new();
    let mut all_hops = Vec::new();
    let mut slice_cost = 0.0f64;
    let mut total_wall_ms = 0u64;

    let skills_temp = write_snapshot_skills_dir(snapshot)?;
    let skill_hash = if check_surface == TargetSurface::Skill {
        skill_name
            .and_then(|n| snapshot.skills.get(n))
            .map(|text| sha256_hex(text.as_bytes()))
            .unwrap_or_default()
    } else {
        String::new()
    };

    let provider = engine.provider();
    let judge_model = cfg
        .judge_model
        .clone()
        .unwrap_or_else(|| provider.model().to_owned());

    for trial in 0..cfg.trials_per_case {
        for case in cases {
            if token.is_cancelled() {
                return Err(AppError::Validation("Eval run cancelled".into()));
            }
            budget.check_budget()?;

            let workspace = tempfile::tempdir()?;
            write_case_setup_files(workspace.path(), &case.setup_files)?;

            let out = engine
                .run_isolated_eval_turn(IsolatedEvalTurnRequest {
                    bot: snapshot.main_bot.clone(),
                    team_bots: snapshot.peers.clone(),
                    workspace_dir: workspace.path().to_path_buf(),
                    skills_dir_override: Some(skills_temp.path().to_path_buf()),
                    prompt: case.prompt.clone(),
                    max_tool_rounds: MAX_TOOL_ROUNDS_PER_CASE,
                    max_delegations: cfg.max_delegations_per_case,
                    max_hops: cfg.max_hops,
                    model_override: cfg.execution_model.clone(),
                    cancellation_token: Some(token.clone()),
                    budget: Some(budget.clone()),
                })
                .await?;

            for hop in &out.delegations {
                all_hops.push(DelegationHop {
                    case_id: case.id.clone(),
                    from_bot: hop.from_bot.clone(),
                    to_bot: hop.to_bot.clone(),
                    kind: hop.kind.clone(),
                    brief_excerpt: hop.brief_excerpt.clone(),
                    reply_excerpt: hop.reply_excerpt.clone(),
                    called_tools: hop.called_tools.clone(),
                    total_tokens: hop.total_tokens,
                    cost_usd: hop.cost_usd,
                });
            }

            let workspace_files = read_watched_files(workspace.path(), case);
            let shell_check_failures =
                run_case_shell_checks(workspace.path(), &case.assertions.shell_checks);

            let (rubric_score, rubric_reason, rubric_cost) = if cfg.rubric_judge_enabled {
                if let Some(rubric) = case
                    .assertions
                    .rubric
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    if budget.check_budget().is_ok() {
                        match score_rubric(
                            &provider,
                            &judge_model,
                            &case.prompt,
                            rubric,
                            &out.reply_text,
                            &workspace_files,
                        )
                        .await
                        {
                            Ok((score, reason, cost, tokens)) => {
                                let micro = (cost * 1_000_000.0).round() as i64;
                                budget.record_raw(EvalCostRole::Judge, micro, tokens);
                                (Some(score), Some(reason), cost)
                            }
                            Err(err) => (None, Some(format!("judge skipped: {err}")), 0.0),
                        }
                    } else {
                        (None, Some("judge skipped: budget cap reached".into()), 0.0)
                    }
                } else {
                    (None, None, 0.0)
                }
            } else {
                (None, None, 0.0)
            };

            let case_cost = out.cost_usd + rubric_cost;
            slice_cost += case_cost;
            total_wall_ms = total_wall_ms.saturating_add(out.wall_ms);

            let obs = SurfaceTrialObservation {
                base: TrialObservation {
                    ended_cleanly: out.ended_cleanly,
                    loaded_skills: out.loaded_skills,
                    called_tools: out.called_tools,
                    workspace_files,
                    shell_check_failures,
                    skill_sha256_before: skill_hash.clone(),
                    skill_sha256_after: skill_hash.clone(),
                    cost_usd: case_cost,
                    wall_ms: out.wall_ms,
                },
                reply_text: out.reply_text,
                rubric_score,
                rubric_reason,
            };
            results.push(evaluate_trial_for_surface(
                case,
                trial,
                &obs,
                check_surface,
                suite.suite.rubric_pass_threshold,
            ));
        }
    }

    Ok((results, all_hops, slice_cost, total_wall_ms))
}

fn mean_score(results: &[CaseResult]) -> f64 {
    if results.is_empty() {
        return 0.0;
    }
    results.iter().map(|r| r.score).sum::<f64>() / results.len() as f64
}

fn tier1_regressed(
    baseline_tier1: &[CaseResult],
    candidate_tier1: &[CaseResult],
) -> Option<String> {
    for base in baseline_tier1 {
        if base.passed {
            if let Some(cand) = candidate_tier1
                .iter()
                .find(|c| c.case_id == base.case_id && c.trial == base.trial)
            {
                if !cand.passed {
                    return Some(format!(
                        "tier1 regression on `{}` trial {}",
                        base.case_id, base.trial
                    ));
                }
            }
        }
    }
    None
}

fn build_surrounding_context(
    snapshot: &WorkspaceSnapshot,
    bot_id: &str,
    surface: TargetSurface,
    skill_text: &str,
) -> Result<SurroundingContext> {
    let bot = snapshot
        .bot_by_id(bot_id)
        .ok_or_else(|| AppError::NotFound(format!("bot `{bot_id}` not found")))?;
    let (sibling_name, sibling_text) = match surface {
        TargetSurface::BotPrompt => ("rules".to_owned(), bot.rules.clone().unwrap_or_default()),
        TargetSurface::BotRules | TargetSurface::Auto => {
            ("system_prompt".to_owned(), bot.system_prompt.clone())
        }
        TargetSurface::Skill => (
            "rules".to_owned(),
            if bot.rules.as_deref().unwrap_or("").is_empty() {
                skill_text.chars().take(400).collect()
            } else {
                bot.rules.clone().unwrap_or_default()
            },
        ),
    };
    Ok(SurroundingContext {
        bot_slug: bot.slug.clone(),
        display_name: bot.display_name.clone(),
        bot_description: bot.description.clone(),
        core_rules_excerpt: chat_prompt!(core.rules).chars().take(800).collect(),
        sibling_surface_name: sibling_name,
        sibling_surface_text: sibling_text,
    })
}

#[allow(clippy::too_many_arguments)]
async fn run_hill_climb_job(
    state: AppState,
    engine: Arc<rushdino_agent::AgentEngine>,
    run_id: String,
    suite: GoldenSuite,
    initial_snapshot: WorkspaceSnapshot,
    forced_surface: Option<TargetSurface>,
    skill_hint: Option<String>,
    cfg: HillClimbConfig,
    token: CancellationToken,
    budget: Arc<EvalBudgetTracker>,
) -> Result<()> {
    let pool = state.pool();
    let provider = engine.provider();
    let opt_model = cfg
        .optimizer_model
        .clone()
        .unwrap_or_else(|| provider.model().to_owned());

    let tier1_cases: Vec<&GoldenCase> = suite
        .cases
        .iter()
        .filter(|c| c.kind != CaseKind::Holdout)
        .collect();
    let holdout_cases: Vec<&GoldenCase> = suite
        .cases
        .iter()
        .filter(|c| c.kind == CaseKind::Holdout)
        .collect();

    let baseline_check_surface = forced_surface.unwrap_or(TargetSurface::Auto);

    // ---- Iteration 0: Baseline ----
    let (base_t1_results, base_t1_hops, c_t1, w_t1) = evaluate_case_slice(
        &engine,
        &initial_snapshot,
        baseline_check_surface,
        skill_hint.as_deref(),
        &suite,
        &tier1_cases,
        &cfg,
        &token,
        &budget,
    )
    .await?;
    let (base_hold_results, base_hold_hops, c_h, w_h) = evaluate_case_slice(
        &engine,
        &initial_snapshot,
        baseline_check_surface,
        skill_hint.as_deref(),
        &suite,
        &holdout_cases,
        &cfg,
        &token,
        &budget,
    )
    .await?;

    let mut base_hops = base_t1_hops.clone();
    base_hops.extend(base_hold_hops);
    let base_wall = w_t1 + w_h;
    let base_t1_score = mean_score(&base_t1_results);
    let base_hold_score = (!base_hold_results.is_empty()).then(|| mean_score(&base_hold_results));
    let mut base_all = base_t1_results.clone();
    base_all.extend(base_hold_results);
    let base_slice_cost = c_t1 + c_h;
    let mut incumbent_summary: ArmSummary =
        summarize_arm("baseline", base_all.clone(), base_slice_cost, base_wall);
    let baseline_overall = incumbent_summary.mean_score;

    let forced_tuple = forced_surface.map(|surf| {
        (
            initial_snapshot.main_bot.id.clone(),
            surf,
            skill_hint.clone(),
        )
    });

    // Run initial system diagnosis (on non-holdout cases only) so even Baseline mode reports bottlenecks.
    let mut cached_diagnosis: Option<SystemBottleneckDiagnosis> = None;
    let diagnosis_lines: Option<Vec<String>> = if budget.check_budget().is_ok() {
        match analyze_system_bottleneck(
            &provider,
            &opt_model,
            &initial_snapshot.roster_overview(),
            &initial_snapshot.installed_skill_names(),
            &suite.cases,
            &base_t1_results,
            &base_t1_hops,
            forced_tuple.clone(),
        )
        .await
        {
            Ok((diag, cost, tokens)) => {
                let micro = (cost * 1_000_000.0).round() as i64;
                budget.record_raw(EvalCostRole::Optimizer, micro, tokens);
                let lines = diag.summary_findings.clone();
                cached_diagnosis = Some(diag);
                Some(lines)
            }
            Err(_) => None,
        }
    } else {
        None
    };

    let base_text = initial_snapshot.read_target_text(
        &initial_snapshot.main_bot.id,
        baseline_check_surface,
        skill_hint.as_deref(),
    )?;

    eval_store::record_iteration(
        pool.as_ref(),
        &run_id,
        0,
        "baseline",
        &initial_snapshot.main_bot.slug,
        baseline_check_surface.as_str(),
        skill_hint.as_deref(),
        &base_text,
        "",
        "Initial baseline evaluation across workspace team",
        "",
        &[],
        Some(base_t1_score),
        base_hold_score,
        Some(baseline_overall),
        &base_all,
        &[],
        &base_hops,
        base_slice_cost,
        base_wall,
    )
    .await?;

    let snap_cost = budget.snapshot();
    eval_store::update_run_progress(
        pool.as_ref(),
        &run_id,
        0,
        Some(baseline_overall),
        Some(baseline_overall),
        Some(0),
        snap_cost.total_cost_usd,
    )
    .await?;
    eval_store::update_run_costs_and_diagnosis(
        pool.as_ref(),
        &run_id,
        snap_cost.bot_cost_usd,
        snap_cost.judge_cost_usd,
        snap_cost.optimizer_cost_usd,
        snap_cost.total_cost_usd,
        snap_cost.total_tokens,
        diagnosis_lines.as_deref(),
    )
    .await?;

    if cfg.mode == "baseline_only" {
        eval_store::finish_run(
            pool.as_ref(),
            &run_id,
            "completed",
            snap_cost.total_cost_usd,
            None,
        )
        .await?;
        return Ok(());
    }

    let mut incumbent_snapshot = initial_snapshot;
    let mut incumbent_t1_results = base_t1_results;
    let mut incumbent_t1_hops = base_t1_hops;
    let mut incumbent_t1_score = base_t1_score;
    let mut best_iteration = 0i64;
    let mut best_score = baseline_overall;
    let mut taboo: Vec<TabooAttempt> = Vec::new();
    let mut no_improve_streak = 0usize;

    for iter in 1..=cfg.max_iterations {
        if token.is_cancelled() {
            let cost_snap = budget.snapshot();
            eval_store::finish_run(
                pool.as_ref(),
                &run_id,
                "stopped",
                cost_snap.total_cost_usd,
                Some("Stopped by operator"),
            )
            .await?;
            return Ok(());
        }
        if let Some(reason) = budget.exhausted_reason() {
            let cost_snap = budget.snapshot();
            eval_store::finish_run(
                pool.as_ref(),
                &run_id,
                "completed",
                cost_snap.total_cost_usd,
                Some(&reason),
            )
            .await?;
            return Ok(());
        }
        if no_improve_streak >= cfg.patience || best_score >= 0.999 {
            break;
        }

        let iter_i64 = i64::try_from(iter).unwrap_or(i64::MAX);
        let started_iter = Instant::now();

        let diagnosis = if iter == 1 {
            if let Some(d) = cached_diagnosis.take() {
                d
            } else {
                budget.check_budget()?;
                let (diag, c_d, t_d) = analyze_system_bottleneck(
                    &provider,
                    &opt_model,
                    &incumbent_snapshot.roster_overview(),
                    &incumbent_snapshot.installed_skill_names(),
                    &suite.cases,
                    &incumbent_t1_results,
                    &incumbent_t1_hops,
                    forced_tuple.clone(),
                )
                .await?;
                budget.record_raw(
                    EvalCostRole::Optimizer,
                    (c_d * 1_000_000.0).round() as i64,
                    t_d,
                );
                diag
            }
        } else {
            budget.check_budget()?;
            let (diag, c_d, t_d) = analyze_system_bottleneck(
                &provider,
                &opt_model,
                &incumbent_snapshot.roster_overview(),
                &incumbent_snapshot.installed_skill_names(),
                &suite.cases,
                &incumbent_t1_results,
                &incumbent_t1_hops,
                forced_tuple.clone(),
            )
            .await?;
            budget.record_raw(
                EvalCostRole::Optimizer,
                (c_d * 1_000_000.0).round() as i64,
                t_d,
            );
            diag
        };

        let target_bot_id = diagnosis.target_bot_id.clone();
        let target_bot_slug = incumbent_snapshot
            .bot_by_id(&target_bot_id)
            .map(|b| b.slug.clone())
            .unwrap_or_else(|| target_bot_id.clone());
        let target_surface = diagnosis.target_surface;
        let target_skill = diagnosis.target_skill.clone();
        let current_target_text = incumbent_snapshot.read_target_text(
            &target_bot_id,
            target_surface,
            target_skill.as_deref(),
        )?;
        let surrounding = build_surrounding_context(
            &incumbent_snapshot,
            &target_bot_id,
            target_surface,
            &current_target_text,
        )?;

        budget.check_budget()?;
        let (outcome, _synth_tokens) = synthesize_candidate_for_diagnosis(
            &provider,
            &opt_model,
            target_surface,
            &current_target_text,
            &suite.cases,
            &surrounding,
            &diagnosis,
            &taboo,
        )
        .await?;

        let (candidate_text, rationale, pruned_summary, synth_cost) = match outcome {
            SynthesisOutcome::GuardRejected {
                errors,
                rationale,
                cost_usd,
                total_tokens,
            } => {
                budget.record_raw(
                    EvalCostRole::Optimizer,
                    (cost_usd * 1_000_000.0).round() as i64,
                    total_tokens,
                );
                let wall_ms = u64::try_from(started_iter.elapsed().as_millis()).unwrap_or(u64::MAX);
                eval_store::record_iteration(
                    pool.as_ref(),
                    &run_id,
                    iter_i64,
                    "guard_rejected",
                    &target_bot_slug,
                    target_surface.as_str(),
                    target_skill.as_deref(),
                    &current_target_text,
                    "",
                    &rationale,
                    "",
                    &errors,
                    None,
                    None,
                    None,
                    &[],
                    &errors,
                    &[],
                    cost_usd,
                    wall_ms,
                )
                .await?;
                taboo.push(TabooAttempt {
                    iteration: iter_i64,
                    status: "guard_rejected".to_owned(),
                    rationale,
                    reason: errors.join("; "),
                });
                no_improve_streak += 1;
                let snap = budget.snapshot();
                eval_store::update_run_progress(
                    pool.as_ref(),
                    &run_id,
                    iter_i64,
                    None,
                    Some(best_score),
                    Some(best_iteration),
                    snap.total_cost_usd,
                )
                .await?;
                eval_store::update_run_costs_and_diagnosis(
                    pool.as_ref(),
                    &run_id,
                    snap.bot_cost_usd,
                    snap.judge_cost_usd,
                    snap.optimizer_cost_usd,
                    snap.total_cost_usd,
                    snap.total_tokens,
                    Some(&diagnosis.summary_findings),
                )
                .await?;
                continue;
            }
            SynthesisOutcome::Proposed {
                candidate,
                rationale,
                pruned_summary,
                cost_usd,
                total_tokens,
            } => {
                budget.record_raw(
                    EvalCostRole::Optimizer,
                    (cost_usd * 1_000_000.0).round() as i64,
                    total_tokens,
                );
                (candidate, rationale, pruned_summary, cost_usd)
            }
        };

        let diff_text = unified_diff(&current_target_text, &candidate_text);
        let mut candidate_snapshot = incumbent_snapshot.clone();
        candidate_snapshot.set_target_text(
            &target_bot_id,
            target_surface,
            target_skill.as_deref(),
            candidate_text.clone(),
        )?;

        // ---- Tier 1: Core + Near-Miss + Invariant ----
        let (cand_t1_results, cand_t1_hops, c1, w1) = evaluate_case_slice(
            &engine,
            &candidate_snapshot,
            target_surface,
            target_skill.as_deref(),
            &suite,
            &tier1_cases,
            &cfg,
            &token,
            &budget,
        )
        .await?;
        let t1_score = mean_score(&cand_t1_results);
        let reg_reason = tier1_regressed(&incumbent_t1_results, &cand_t1_results);
        let insufficient_gain =
            t1_score + 1e-9 < incumbent_t1_score + cfg.min_delta && incumbent_t1_score < 0.999;

        if reg_reason.is_some() || insufficient_gain {
            let iter_cost = synth_cost + c1;
            let reason = reg_reason.unwrap_or_else(|| {
                format!(
                    "tier1 early-reject: score {t1_score:.2} did not beat {incumbent_t1_score:.2} by {:.2}",
                    cfg.min_delta
                )
            });
            eval_store::record_iteration(
                pool.as_ref(),
                &run_id,
                iter_i64,
                "discarded",
                &target_bot_slug,
                target_surface.as_str(),
                target_skill.as_deref(),
                &candidate_text,
                &diff_text,
                &rationale,
                &pruned_summary,
                &[],
                Some(t1_score),
                None,
                Some(t1_score),
                &cand_t1_results,
                std::slice::from_ref(&reason),
                &cand_t1_hops,
                iter_cost,
                w1,
            )
            .await?;
            taboo.push(TabooAttempt {
                iteration: iter_i64,
                status: "discarded".to_owned(),
                rationale,
                reason,
            });
            no_improve_streak += 1;
            let snap = budget.snapshot();
            eval_store::update_run_progress(
                pool.as_ref(),
                &run_id,
                iter_i64,
                None,
                Some(best_score),
                Some(best_iteration),
                snap.total_cost_usd,
            )
            .await?;
            eval_store::update_run_costs_and_diagnosis(
                pool.as_ref(),
                &run_id,
                snap.bot_cost_usd,
                snap.judge_cost_usd,
                snap.optimizer_cost_usd,
                snap.total_cost_usd,
                snap.total_tokens,
                Some(&diagnosis.summary_findings),
            )
            .await?;
            continue;
        }

        // ---- Tier 2: Holdout + Promotion Gate ----
        let (cand_hold_results, cand_hold_hops, c2, w2) = evaluate_case_slice(
            &engine,
            &candidate_snapshot,
            target_surface,
            target_skill.as_deref(),
            &suite,
            &holdout_cases,
            &cfg,
            &token,
            &budget,
        )
        .await?;
        let iter_cost = synth_cost + c1 + c2;
        let iter_wall = w1 + w2;
        let hold_score = (!cand_hold_results.is_empty()).then(|| mean_score(&cand_hold_results));

        let mut cand_hops = cand_t1_hops.clone();
        cand_hops.extend(cand_hold_hops);
        let mut cand_all = cand_t1_results.clone();
        cand_all.extend(cand_hold_results);
        let cand_summary = summarize_arm("candidate", cand_all.clone(), iter_cost, iter_wall);

        let bloat_chars = candidate_text
            .chars()
            .count()
            .saturating_sub(current_target_text.chars().count());
        let bloat_penalty =
            0.02 * (bloat_chars as f64 / max_chars_for_surface(target_surface) as f64);
        let adjusted_score = (cand_summary.mean_score - bloat_penalty).max(0.0);

        let mut gate_suite = suite.clone();
        gate_suite.suite.max_budget_usd = cfg.max_budget_usd;
        let verdict =
            evaluate_promotion_gate(&gate_suite, &incumbent_summary, &cand_summary, false);
        let strictly_better = adjusted_score > best_score + 0.005 || verdict.promoted;

        if verdict.promoted && strictly_better {
            eval_store::record_iteration(
                pool.as_ref(),
                &run_id,
                iter_i64,
                "kept",
                &target_bot_slug,
                target_surface.as_str(),
                target_skill.as_deref(),
                &candidate_text,
                &diff_text,
                &rationale,
                &pruned_summary,
                &[],
                Some(t1_score),
                hold_score,
                Some(adjusted_score),
                &cand_all,
                &verdict.reasons,
                &cand_hops,
                iter_cost,
                iter_wall,
            )
            .await?;
            incumbent_snapshot = candidate_snapshot;
            incumbent_t1_results = cand_t1_results;
            incumbent_t1_hops = cand_t1_hops;
            incumbent_t1_score = t1_score;
            incumbent_summary = cand_summary;
            best_iteration = iter_i64;
            best_score = adjusted_score;
            no_improve_streak = 0;
        } else {
            let reason = if verdict.reasons.is_empty() {
                format!("adjusted score {adjusted_score:.3} did not beat incumbent {best_score:.3}")
            } else {
                verdict.reasons.join("; ")
            };
            eval_store::record_iteration(
                pool.as_ref(),
                &run_id,
                iter_i64,
                "discarded",
                &target_bot_slug,
                target_surface.as_str(),
                target_skill.as_deref(),
                &candidate_text,
                &diff_text,
                &rationale,
                &pruned_summary,
                &[],
                Some(t1_score),
                hold_score,
                Some(adjusted_score),
                &cand_all,
                std::slice::from_ref(&reason),
                &cand_hops,
                iter_cost,
                iter_wall,
            )
            .await?;
            taboo.push(TabooAttempt {
                iteration: iter_i64,
                status: "discarded".to_owned(),
                rationale,
                reason,
            });
            no_improve_streak += 1;
        }

        let snap = budget.snapshot();
        eval_store::update_run_progress(
            pool.as_ref(),
            &run_id,
            iter_i64,
            None,
            Some(best_score),
            Some(best_iteration),
            snap.total_cost_usd,
        )
        .await?;
        eval_store::update_run_costs_and_diagnosis(
            pool.as_ref(),
            &run_id,
            snap.bot_cost_usd,
            snap.judge_cost_usd,
            snap.optimizer_cost_usd,
            snap.total_cost_usd,
            snap.total_tokens,
            Some(&diagnosis.summary_findings),
        )
        .await?;
    }

    let snap = budget.snapshot();
    let final_status = if token.is_cancelled() {
        "stopped"
    } else {
        "completed"
    };
    eval_store::finish_run(
        pool.as_ref(),
        &run_id,
        final_status,
        snap.total_cost_usd,
        snap.exhausted_reason.as_deref(),
    )
    .await
}

async fn apply_surface_text(
    state: &AppState,
    bot_id: &str,
    surface: TargetSurface,
    skill: Option<&str>,
    new_text: &str,
) -> Result<()> {
    match surface {
        TargetSurface::Skill => {
            let skill_name = skill
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| AppError::Validation("missing skill name".into()))?;
            write_skill_text_atomic(&state.config().data_dir, skill_name, new_text)
        }
        TargetSurface::BotPrompt | TargetSurface::BotRules | TargetSurface::Auto => {
            let existing = resolve_bot_template(state, bot_id).await?;
            let data_capable = teammate_is_data_capable(&existing);
            let input = PersistTeammateInput {
                name: existing.id.clone(),
                display_name: None,
                description: None,
                system_prompt: (surface == TargetSurface::BotPrompt).then(|| new_text.to_owned()),
                rules: (surface != TargetSurface::BotPrompt).then(|| new_text.to_owned()),
                icon: None,
                skills: None,
                color: None,
                avatar: None,
                inbox_enabled: None,
                data_capable,
                claim_tags: None,
                temperament: None,
                profile_id: None,
                model: None,
                model_tier: None,
                effort: None,
                create: false,
                greet: None,
            };
            workspace_services::update_agent(state, &existing.id, input).await?;
            Ok(())
        }
    }
}

/// Applies all net kept edits up to `req.iteration` (or `best_iteration`) as a single versioned
/// change bundle so the entire system upgrade can be rolled back in one click.
pub async fn apply_run(
    state: &AppState,
    run_id: &str,
    req: ApplyEvalRunRequest,
) -> Result<EvalPromptVersionRecord> {
    let detail = eval_store::get_run_detail(state.pool().as_ref(), run_id).await?;
    let target_iter = req.iteration.or(detail.run.best_iteration).unwrap_or(0);

    // Collect latest kept edit per `(target_bot, target_surface, target_skill)` up to `target_iter`.
    type TargetKey = (String, String, Option<String>);
    let mut net_targets: BTreeMap<TargetKey, &eval_store::EvalIterationRecord> = BTreeMap::new();
    for item in &detail.iterations {
        if item.iteration <= target_iter && item.status == "kept" {
            net_targets.insert(
                (
                    item.target_bot.clone(),
                    item.target_surface.clone(),
                    item.target_skill.clone(),
                ),
                item,
            );
        }
    }

    if net_targets.is_empty() {
        let fallback = detail
            .iterations
            .iter()
            .find(|i| i.iteration == target_iter)
            .ok_or_else(|| AppError::NotFound(format!("iteration {target_iter} not found")))?;
        net_targets.insert(
            (
                if fallback.target_bot.is_empty() {
                    detail.run.target_bot.clone()
                } else {
                    fallback.target_bot.clone()
                },
                if fallback.target_surface.is_empty() {
                    detail.run.target_surface.clone()
                } else {
                    fallback.target_surface.clone()
                },
                fallback
                    .target_skill
                    .clone()
                    .or_else(|| detail.run.skill.clone()),
            ),
            fallback,
        );
    }

    let bundle_id = uuid::Uuid::new_v4().to_string();
    let mut latest_record: Option<EvalPromptVersionRecord> = None;

    for ((bot_sel, surf_raw, sk), iter_rec) in net_targets {
        let surface = TargetSurface::from_str_opt(&surf_raw)
            .ok_or_else(|| AppError::Validation(format!("invalid surface: {surf_raw}")))?;
        let bot = resolve_bot_template(state, &bot_sel).await?;
        let before_text =
            surface_text_from_bot(&bot, &state.config().data_dir, surface, sk.as_deref())?;
        if before_text.trim() == iter_rec.candidate_text.trim() {
            continue;
        }
        let before_hash = sha256_hex(before_text.as_bytes());
        let after_hash = sha256_hex(iter_rec.candidate_text.as_bytes());
        apply_surface_text(
            state,
            &bot.id,
            surface,
            sk.as_deref(),
            &iter_rec.candidate_text,
        )
        .await?;

        let saved = eval_store::insert_prompt_version(
            state.pool().as_ref(),
            run_id,
            iter_rec.iteration,
            &bot.id,
            surface,
            sk.as_deref(),
            Some(&bundle_id),
            &before_text,
            &iter_rec.candidate_text,
            &before_hash,
            &after_hash,
        )
        .await?;
        latest_record = Some(saved);
    }

    latest_record.ok_or_else(|| {
        AppError::Validation("selected iteration matches the current live text".into())
    })
}

pub async fn rollback_version(
    state: &AppState,
    version_id: &str,
) -> Result<EvalPromptVersionRecord> {
    let ver = eval_store::get_prompt_version(state.pool().as_ref(), version_id).await?;
    if ver.rolled_back_at.is_some() {
        return Err(AppError::Conflict("version already rolled back".into()));
    }
    let surface = TargetSurface::from_str_opt(&ver.target_surface)
        .ok_or_else(|| AppError::Validation(format!("invalid surface: {}", ver.target_surface)))?;
    apply_surface_text(
        state,
        &ver.target_bot,
        surface,
        ver.skill.as_deref(),
        &ver.before_text,
    )
    .await?;
    eval_store::mark_version_rolled_back(state.pool().as_ref(), version_id).await
}

pub async fn rollback_bundle(
    state: &AppState,
    bundle_id: &str,
) -> Result<EvalRollbackBundleResponse> {
    let versions = eval_store::list_versions_by_bundle(state.pool().as_ref(), bundle_id).await?;
    if versions.is_empty() {
        return Err(AppError::NotFound(format!("eval bundle {bundle_id}")));
    }
    let mut rolled_back = Vec::new();
    for ver in versions.into_iter().rev() {
        if ver.rolled_back_at.is_some() {
            continue;
        }
        let surface = TargetSurface::from_str_opt(&ver.target_surface).ok_or_else(|| {
            AppError::Validation(format!("invalid surface: {}", ver.target_surface))
        })?;
        apply_surface_text(
            state,
            &ver.target_bot,
            surface,
            ver.skill.as_deref(),
            &ver.before_text,
        )
        .await?;
        let updated = eval_store::mark_version_rolled_back(state.pool().as_ref(), &ver.id).await?;
        rolled_back.push(updated);
    }
    if rolled_back.is_empty() {
        return Err(AppError::Conflict("bundle already rolled back".into()));
    }
    Ok(EvalRollbackBundleResponse {
        bundle_id: bundle_id.to_owned(),
        rolled_back,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rushdino_dreaming::golden_eval::CaseKind;

    #[test]
    fn validates_skill_names_and_writes_skill_atomically() {
        assert!(validate_skill_name("code-review").is_ok());
        assert!(validate_skill_name("").is_err());
        assert!(validate_skill_name("../escape").is_err());
        assert!(validate_skill_name("foo/bar").is_err());

        let home = tempfile::tempdir().unwrap();
        write_skill_text_atomic(
            home.path(),
            "code-review",
            "---\nname: code-review\n---\nCheck diffs.\n",
        )
        .unwrap();
        let read_back = read_skill_text(home.path(), "code-review").unwrap();
        assert!(read_back.contains("Check diffs."));
    }

    #[test]
    fn detects_tier1_regressions() {
        let pass = CaseResult {
            case_id: "core_1".into(),
            kind: CaseKind::Core,
            trial: 0,
            passed: true,
            deterministic_passed: true,
            rubric_score: None,
            rubric_reason: None,
            score: 1.0,
            skill_unchanged: true,
            failures: Vec::new(),
            cost_usd: 0.01,
            wall_ms: 50,
        };
        let fail = CaseResult {
            passed: false,
            deterministic_passed: false,
            score: 0.0,
            ..pass.clone()
        };
        let baseline = std::slice::from_ref(&pass);
        assert!(tier1_regressed(baseline, &[fail]).is_some());
        assert!(tier1_regressed(baseline, baseline).is_none());
    }
}
