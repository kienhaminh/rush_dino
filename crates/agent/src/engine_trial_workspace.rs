//! Trial copies after the run: diff artifacts, apply, discard and the startup sweep.
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use chrono::{Duration, Utc};
use rushdino_common::{config::ExperimentsConfig, AppError, Result};

use crate::{
    engine::AgentEngine,
    experiments::{TrialDir, TrialInput, TrialStore},
    workspace_fork::{self, ApplyReport, Diff},
    TrialRun,
};

pub const TRIAL_INTERRUPTED: &str = "interrupted";
pub const TRIAL_DISCARDED: &str = "discarded";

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
        let task = tokio::spawn(async move {
            engine.run_trials(input, workspace, runs, settings).await;
        });
        let mut tasks = self
            .runtime
            .trial_tasks
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let running = tasks.entry(experiment_id).or_default();
        running.retain(|task| !task.is_finished());
        running.push(task);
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
    pub async fn apply_trial(
        &self,
        experiment_id: &str,
        trial_id: &str,
        target: PathBuf,
    ) -> Result<ApplyReport> {
        let diff = self.trial_diff(experiment_id, trial_id).await?;
        let trial = self.trials.trial(trial_id).await?;
        let blobs = TrialDir::new(&self.trials_dir, trial_id).blobs();
        let path = target.display().to_string();
        let report =
            tokio::task::spawn_blocking(move || workspace_fork::apply(&target, &diff, &blobs))
                .await
                .map_err(|e| AppError::Agent(format!("apply task failed: {e}")))??;
        let json = serde_json::to_value(&report).map_err(|e| AppError::Agent(e.to_string()))?;
        self.trials.record_apply(&trial, &path, &json).await?;
        Ok(report)
    }

    /// Archives the Experiment, stops its running Trials and removes every
    /// copy, Trial home and artifact it left.
    pub async fn discard_experiment(
        &self,
        experiment_id: &str,
    ) -> Result<crate::experiments::Experiment> {
        let experiment = self.experiments.archive_experiment(experiment_id).await?;
        let tasks = self
            .runtime
            .trial_tasks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(experiment_id)
            .unwrap_or_default();
        for task in tasks {
            task.abort();
            let _ = task.await;
        }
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
