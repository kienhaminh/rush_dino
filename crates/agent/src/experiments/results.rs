//! Per-model and per-Trial figures of an Experiment, with the spread over repeats.
use std::collections::BTreeMap;

use serde::Serialize;

use super::{ExperimentModel, SuiteRun, Trial, TrialInput};
use crate::{
    tracing::{
        cohort::{self, CohortFigures},
        rollup::RollupRow,
    },
    workspace_fork::{ApplyReport, ChangeKind, Diff},
};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExperimentResults {
    pub experiment_id: String,
    pub mixed_epochs: bool,
    pub models: Vec<ModelResults>,
    pub inputs: Vec<InputResults>,
}

/// Figures over every Trial the model ran in the Experiment.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelResults {
    #[serde(flatten)]
    pub model: ExperimentModel,
    pub trials: usize,
    pub figures: CohortFigures,
    pub mixed_epochs: bool,
    pub epoch_cohorts: Vec<EpochCohort>,
}

/// Per-model aggregates over every input of one suite run.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SuiteRunResults {
    pub run: SuiteRun,
    /// True once no Trial of the run is queued or running.
    pub finished: bool,
    pub mixed_epochs: bool,
    pub models: Vec<SuiteModelResults>,
    pub inputs: Vec<SuiteInputResults>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SuiteModelResults {
    #[serde(flatten)]
    pub model: ExperimentModel,
    pub trials: usize,
    pub status_counts: BTreeMap<String, usize>,
    /// Over every Trial of the model in the run.
    pub figures: CohortFigures,
    /// Mean and spread per Trial over the run's completed Trials.
    pub per_trial: BTreeMap<&'static str, Spread>,
    pub mixed_epochs: bool,
    pub epoch_cohorts: Vec<EpochCohort>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SuiteInputResults {
    pub position: i64,
    pub input: TrialInput,
    pub mixed_epochs: bool,
    pub models: Vec<InputModelResults>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InputResults {
    pub input: TrialInput,
    pub mixed_epochs: bool,
    pub models: Vec<InputModelResults>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InputModelResults {
    #[serde(flatten)]
    pub model: ExperimentModel,
    pub status_counts: BTreeMap<String, usize>,
    /// Over completed Trials, per figure.
    pub spread: BTreeMap<&'static str, Spread>,
    pub mixed_epochs: bool,
    pub epoch_cohorts: Vec<EpochCohort>,
    pub trials: Vec<TrialResult>,
}

impl InputModelResults {
    pub fn of(model: ExperimentModel, runs: Vec<(TrialResult, Vec<RollupRow>)>) -> Self {
        let epoch_cohorts = epoch_cohorts(&runs);
        let trials: Vec<_> = runs.into_iter().map(|(trial, _)| trial).collect();
        Self {
            model,
            status_counts: status_counts(&trials),
            spread: spread(&trials),
            mixed_epochs: epoch_cohorts.len() > 1,
            epoch_cohorts,
            trials,
        }
    }
}

/// Figures and completed-Trial spread for one frozen harness Epoch.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EpochCohort {
    pub epoch_id: String,
    pub trials: usize,
    pub status_counts: BTreeMap<String, usize>,
    pub figures: CohortFigures,
    pub spread: BTreeMap<&'static str, Spread>,
}

pub fn epoch_cohorts(runs: &[(TrialResult, Vec<RollupRow>)]) -> Vec<EpochCohort> {
    let mut groups: BTreeMap<&str, Vec<&(TrialResult, Vec<RollupRow>)>> = BTreeMap::new();
    for run in runs {
        groups.entry(&run.0.trial.epoch_id).or_default().push(run);
    }
    groups
        .into_iter()
        .map(|(epoch_id, runs)| {
            let trials: Vec<_> = runs.iter().map(|(trial, _)| trial.clone()).collect();
            EpochCohort {
                epoch_id: epoch_id.to_owned(),
                trials: trials.len(),
                status_counts: status_counts(&trials),
                figures: cohort::figures(runs.iter().flat_map(|(_, rows)| rows.iter())),
                spread: spread(&trials),
            }
        })
        .collect()
}

/// `items` grouped by model: the Experiment's listed models first, then any other
/// model a Trial ran (a drift run's current model); models without items are left out.
pub fn by_model<T>(
    listed: &[ExperimentModel],
    items: Vec<(ExperimentModel, T)>,
) -> Vec<(ExperimentModel, Vec<T>)> {
    let mut groups: Vec<(ExperimentModel, Vec<T>)> =
        listed.iter().map(|m| (m.clone(), Vec::new())).collect();
    for (model, item) in items {
        match groups.iter_mut().find(|(m, _)| *m == model) {
            Some((_, group)) => group.push(item),
            None => groups.push((model, vec![item])),
        }
    }
    groups.retain(|(_, group)| !group.is_empty());
    groups
}

pub fn status_counts(trials: &[TrialResult]) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for trial in trials {
        *counts.entry(trial.trial.status.clone()).or_default() += 1;
    }
    counts
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrialResult {
    #[serde(flatten)]
    pub trial: Trial,
    pub figures: CohortFigures,
    pub duration_ms: Option<i64>,
    /// `None` while the Trial has no diff artifact.
    pub diff: Option<DiffSummary>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileChange {
    pub path: String,
    pub kind: ChangeKind,
    pub binary: bool,
    pub lines_added: Option<u64>,
    pub lines_removed: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffSummary {
    pub files_changed: usize,
    /// Summed over files with known line counts.
    pub lines_added: u64,
    pub lines_removed: u64,
    pub files: Vec<FileChange>,
    pub excluded_changed: Vec<String>,
    /// What applying it to the input's Project folder would do now; `None`
    /// without a Project folder.
    pub apply_preview: Option<ApplyReport>,
}

impl DiffSummary {
    pub fn of(diff: &Diff, apply_preview: Option<ApplyReport>) -> Self {
        let files: Vec<FileChange> = diff
            .changes
            .iter()
            .map(|change| FileChange {
                path: change.path.clone(),
                kind: change.kind,
                binary: change.binary,
                lines_added: change.lines.map(|l| l.added),
                lines_removed: change.lines.map(|l| l.removed),
            })
            .collect();
        Self {
            files_changed: files.len(),
            lines_added: files.iter().filter_map(|f| f.lines_added).sum(),
            lines_removed: files.iter().filter_map(|f| f.lines_removed).sum(),
            files,
            excluded_changed: diff.excluded_changed.clone(),
            apply_preview,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Spread {
    pub n: usize,
    pub mean: f64,
    pub min: f64,
    pub max: f64,
    /// Population standard deviation.
    pub stddev: f64,
}

impl Spread {
    pub fn of(values: &[f64]) -> Option<Self> {
        if values.is_empty() {
            return None;
        }
        let n = values.len();
        let mean = values.iter().sum::<f64>() / n as f64;
        let variance = values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n as f64;
        Some(Self {
            n,
            mean,
            min: values.iter().copied().fold(f64::INFINITY, f64::min),
            max: values.iter().copied().fold(f64::NEG_INFINITY, f64::max),
            stddev: variance.sqrt(),
        })
    }
}

type Pick = fn(&TrialResult) -> Option<f64>;

const FIGURES: [(&str, Pick); 15] = [
    ("promptTokens", |t| Some(t.figures.tokens.prompt as f64)),
    ("completionTokens", |t| {
        Some(t.figures.tokens.completion as f64)
    }),
    ("cacheReadTokens", |t| {
        Some(t.figures.tokens.cache_read as f64)
    }),
    ("cacheWriteTokens", |t| {
        Some(t.figures.tokens.cache_write as f64)
    }),
    ("costMicroUsd", |t| Some(t.figures.cost_micro_usd as f64)),
    ("cacheHitRate", |t| t.figures.cache_hit_rate),
    ("latencyP50Ms", |t| t.figures.latency_p50_ms),
    ("latencyP95Ms", |t| t.figures.latency_p95_ms),
    ("llmCalls", |t| Some(t.figures.calls as f64)),
    ("toolCalls", |t| Some(t.figures.tool_calls as f64)),
    ("failures", |t| Some(t.figures.failures as f64)),
    ("durationMs", |t| t.duration_ms.map(|ms| ms as f64)),
    ("filesChanged", |t| {
        t.diff.as_ref().map(|d| d.files_changed as f64)
    }),
    ("linesAdded", |t| {
        t.diff.as_ref().map(|d| d.lines_added as f64)
    }),
    ("linesRemoved", |t| {
        t.diff.as_ref().map(|d| d.lines_removed as f64)
    }),
];

/// Mean and spread per figure over the completed Trials in `trials`.
pub fn spread(trials: &[TrialResult]) -> BTreeMap<&'static str, Spread> {
    let completed: Vec<&TrialResult> = trials
        .iter()
        .filter(|t| t.trial.status == "completed")
        .collect();
    FIGURES
        .iter()
        .filter_map(|(name, pick)| {
            let values: Vec<f64> = completed.iter().filter_map(|t| pick(t)).collect();
            Some((*name, Spread::of(&values)?))
        })
        .collect()
}

pub fn duration_ms(trial: &Trial) -> Option<i64> {
    let parse = |at: &Option<String>| chrono::DateTime::parse_from_rfc3339(at.as_deref()?).ok();
    Some((parse(&trial.finished_at)? - parse(&trial.started_at)?).num_milliseconds())
}
