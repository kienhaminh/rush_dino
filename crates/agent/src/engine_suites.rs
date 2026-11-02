//! Running a benchmark suite's inputs with an Experiment's models.
use std::{collections::BTreeSet, path::PathBuf, sync::Arc};

use rushdino_common::{config::ExperimentsConfig, Result};

use crate::{
    engine::AgentEngine,
    experiments::{
        results::{
            by_model, epoch_cohorts, spread, status_counts, InputModelResults, SuiteInputResults,
            SuiteModelResults, SuiteRunResults, TrialResult,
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
        let listed = self.experiments.models(&run.experiment_id).await?;
        let mut all = Vec::new();
        let mut inputs = Vec::new();
        let mut finished = true;
        for (position, input_id) in run.input_ids.iter().enumerate() {
            let input = self.trials.input(&run.experiment_id, input_id).await?;
            let mut results = Vec::new();
            for trial in self.trials.trials(input_id).await? {
                finished &= !matches!(trial.status.as_str(), "queued" | "running");
                let (result, rows) = self.trial_result(trial, None).await?;
                all.push((result.trial.model.clone(), (result.clone(), rows.clone())));
                results.push((result.trial.model.clone(), (result, rows)));
            }
            inputs.push(SuiteInputResults {
                position: position as i64,
                input,
                mixed_epochs: results
                    .iter()
                    .map(|(_, (trial, _))| &trial.trial.epoch_id)
                    .collect::<BTreeSet<_>>()
                    .len()
                    > 1,
                models: by_model(&listed, results)
                    .into_iter()
                    .map(|(model, trials)| InputModelResults::of(model, trials))
                    .collect(),
            });
        }
        let mixed_epochs = all
            .iter()
            .map(|(_, (trial, _))| &trial.trial.epoch_id)
            .collect::<BTreeSet<_>>()
            .len()
            > 1;
        let models = by_model(&listed, all)
            .into_iter()
            .map(|(model, runs)| {
                let epoch_cohorts = epoch_cohorts(&runs);
                let (trials, rows): (Vec<TrialResult>, Vec<Vec<RollupRow>>) =
                    runs.into_iter().unzip();
                SuiteModelResults {
                    trials: trials.len(),
                    status_counts: status_counts(&trials),
                    figures: cohort::figures(&rows.into_iter().flatten().collect::<Vec<_>>()),
                    per_trial: spread(&trials),
                    mixed_epochs: epoch_cohorts.len() > 1,
                    epoch_cohorts,
                    model,
                }
            })
            .collect();
        Ok(SuiteRunResults {
            run,
            finished,
            mixed_epochs,
            models,
            inputs,
        })
    }
}
