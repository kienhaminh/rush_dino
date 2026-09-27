//! Running a benchmark suite's inputs against an Experiment's Variants.
use std::{collections::BTreeMap, path::PathBuf, sync::Arc};

use rushdino_common::{config::ExperimentsConfig, Result};

use crate::{
    engine::AgentEngine,
    experiments::{
        results::{
            duration_ms, spread, InputVariantResults, SuiteInputResults, SuiteRunResults,
            SuiteVariantResults, TrialResult,
        },
        SuiteRun, SuiteStore, TrialInput,
    },
    tracing::{
        cohort,
        purpose::{self, Purpose},
        rollup::RollupRow,
    },
    TrialRun,
};

/// One suite input, queued as an Experiment input with its Trials.
pub struct SuiteInputRun {
    pub position: i64,
    pub input: TrialInput,
    pub workspace: Option<PathBuf>,
    pub runs: Vec<TrialRun>,
}

fn status_counts(trials: &[TrialResult]) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for trial in trials {
        *counts.entry(trial.trial.status.clone()).or_default() += 1;
    }
    counts
}

impl AgentEngine {
    pub fn suites(&self) -> &SuiteStore {
        &self.suites
    }

    /// Runs the inputs one after another and keeps the web responses they
    /// record; a scheduled run's calls carry the `drift` purpose.
    pub fn spawn_suite_run(
        self: &Arc<Self>,
        run: SuiteRun,
        inputs: Vec<SuiteInputRun>,
        settings: ExperimentsConfig,
    ) {
        let engine = self.clone();
        let experiment_id = run.experiment_id.clone();
        let (stop, signal) = tokio::sync::watch::channel(None);
        let task = tokio::spawn(async move {
            for SuiteInputRun {
                position,
                input,
                workspace,
                runs,
            } in inputs
            {
                if signal.borrow().is_some() {
                    break;
                }
                let input_id = input.id.clone();
                let trials =
                    engine.run_trials(input, workspace, runs, settings.clone(), signal.clone());
                if run.schedule_id.is_some() {
                    purpose::within(Purpose::Drift, trials).await;
                } else {
                    trials.await;
                }
                if let Err(error) = engine
                    .suites
                    .record_web_cache(&run, position, &input_id)
                    .await
                {
                    tracing::warn!(run_id = %run.id, %error, "suite web fixtures not recorded");
                }
            }
        });
        self.runtime
            .track_trials(&experiment_id, crate::runtime::TrialBatch { task, stop });
    }

    pub async fn suite_run_results(&self, run_id: &str) -> Result<SuiteRunResults> {
        let run = self.suites.run(run_id).await?;
        let variants = self.experiments.variants(&run.experiment_id).await?;
        let mut by_variant: BTreeMap<String, (Vec<TrialResult>, Vec<RollupRow>)> = BTreeMap::new();
        let mut inputs = Vec::new();
        let mut finished = true;
        for (position, input_id) in run.input_ids.iter().enumerate() {
            let input = self.trials.input(&run.experiment_id, input_id).await?;
            let mut per_input: BTreeMap<String, Vec<TrialResult>> = BTreeMap::new();
            for trial in self.trials.trials(input_id).await? {
                finished &= !matches!(trial.status.as_str(), "queued" | "running");
                let rows = self.trial_rows(&trial).await?;
                let result = TrialResult {
                    figures: cohort::figures(&rows),
                    duration_ms: duration_ms(&trial),
                    diff: self.diff_summary(&trial.id, None).await?,
                    trial,
                };
                let (trials, all) = by_variant
                    .entry(result.trial.variant_id.clone())
                    .or_default();
                trials.push(result.clone());
                all.extend(rows);
                per_input
                    .entry(result.trial.variant_id.clone())
                    .or_default()
                    .push(result);
            }
            inputs.push(SuiteInputResults {
                position: position as i64,
                input,
                variants: variants
                    .iter()
                    .filter_map(|variant| {
                        let trials = per_input.remove(&variant.id)?;
                        Some(InputVariantResults {
                            variant_id: variant.id.clone(),
                            name: variant.name.clone(),
                            status_counts: status_counts(&trials),
                            spread: spread(&trials),
                            trials,
                        })
                    })
                    .collect(),
            });
        }
        let variants = variants
            .into_iter()
            .filter_map(|variant| {
                let (trials, rows) = by_variant.remove(&variant.id)?;
                Some(SuiteVariantResults {
                    trials: trials.len(),
                    status_counts: status_counts(&trials),
                    figures: cohort::figures(&rows),
                    per_trial: spread(&trials),
                    variant_id: variant.id,
                    name: variant.name,
                    model: variant.spec.model,
                })
            })
            .collect();
        Ok(SuiteRunResults {
            run,
            finished,
            variants,
            inputs,
        })
    }
}
