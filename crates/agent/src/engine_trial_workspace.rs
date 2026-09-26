//! Trial copies after the run: diff artifacts, apply, discard and the startup sweep.
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use chrono::{Duration, Utc};
use rushdino_common::{config::ExperimentsConfig, AppError, Result};

use crate::{
    engine::AgentEngine,
    experiments::{Trial, TrialDir, TrialInput, TrialStore},
    workspace_fork::{self, ApplyReport, Diff},
    TrialRun,
};

pub const TRIAL_INTERRUPTED: &str = "interrupted";
pub const TRIAL_DISCARDED: &str = "discarded";
pub const TRIAL_STOPPED: &str = "operator_stopped";

impl AgentEngine {
    /// Runs the Trials in the background, tracked so a discard can stop them.
    pub fn spawn_trials(
        self: &Arc<Self>,
        input: TrialInput,
        workspace: Option<PathBuf>,
        runs: Vec<TrialRun>,
        settings: ExperimentsConfig,
    ) {
        let engine = self.clone();
        let experiment_id = input.experiment_id.clone();
        let (stop, signal) = tokio::sync::watch::channel(None);
        let task = tokio::spawn(async move {
            engine
                .run_trials(input, workspace, runs, settings, signal)
                .await;
        });
        self.runtime
            .track_trials(&experiment_id, crate::runtime::TrialBatch { task, stop });
    }

    /// Stops the Experiment's running and queued Trials with `reason` and
    /// waits until they end.
    pub async fn stop_trials(&self, experiment_id: &str, reason: &'static str) {
        for batch in self.runtime.take_trials(experiment_id) {
            let _ = batch.stop.send(Some(reason));
            let _ = batch.task.await;
        }
    }

    pub async fn trial_diff(&self, experiment_id: &str, trial_id: &str) -> Result<Diff> {
        let trial = self.trials.trial(trial_id).await?;
        if trial.experiment_id != experiment_id {
            return Err(AppError::NotFound(format!(
                "trial {trial_id} in experiment {experiment_id}"
            )));
        }
        TrialDir::new(&self.trials_dir, trial_id).diff()
    }

    /// Three-way applies the Trial's diff to `target` and records it with the Experiment.
    pub async fn apply_trial(&self, trial: &Trial, target: PathBuf) -> Result<ApplyReport> {
        let dir = TrialDir::new(&self.trials_dir, &trial.id);
        let (diff, blobs) = (dir.diff()?, dir.blobs());
        let path = target.display().to_string();
        let report =
            workspace_fork::blocking(move || workspace_fork::apply(&target, &diff, &blobs)).await?;
        let json = serde_json::to_value(&report).map_err(|e| AppError::Agent(e.to_string()))?;
        self.trials.record_apply(trial, &path, &json).await?;
        Ok(report)
    }

    /// Archives the Experiment, stops its running Trials and removes every
    /// copy, Trial home and artifact it left.
    pub async fn discard_experiment(
        &self,
        experiment_id: &str,
    ) -> Result<crate::experiments::Experiment> {
        let experiment = self.experiments.archive_experiment(experiment_id).await?;
        self.stop_trials(experiment_id, TRIAL_DISCARDED).await;
        self.trials
            .end_unfinished(Some(experiment_id), "stopped", TRIAL_DISCARDED)
            .await?;
        for trial_id in self.trials.experiment_trial_ids(experiment_id).await? {
            TrialDir::new(&self.trials_dir, &trial_id).remove_all();
        }
        Ok(experiment)
    }
}

/// Before serving: ends Trials a previous process left running, removes
/// every copy and Trial home, and artifacts past retention or orphaned.
pub async fn sweep_trials(
    trials: &TrialStore,
    trials_dir: &Path,
    retention_days: u32,
) -> Result<()> {
    let interrupted = trials
        .end_unfinished(None, "failed", TRIAL_INTERRUPTED)
        .await?;
    if interrupted > 0 {
        tracing::warn!(interrupted, "trials interrupted by a restart");
    }
    let Ok(entries) = std::fs::read_dir(trials_dir) else {
        return Ok(());
    };
    let cutoff = Utc::now() - Duration::days(i64::from(retention_days));
    for entry in entries.flatten() {
        let Some(trial_id) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let dir = TrialDir::new(trials_dir, &trial_id);
        let expired = match trials.trial(&trial_id).await {
            Ok(trial) => trial
                .finished_at
                .and_then(|at| chrono::DateTime::parse_from_rfc3339(&at).ok())
                .is_none_or(|at| at < cutoff),
            Err(AppError::NotFound(_)) => true,
            Err(error) => return Err(error),
        };
        if expired || !dir.has_diff() {
            dir.remove_all();
        } else {
            dir.remove_scratch();
        }
    }
    Ok(())
}
