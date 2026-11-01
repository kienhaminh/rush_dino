//! Trial results: per-model figures side by side (ADR 0007).
use std::{collections::BTreeMap, path::PathBuf};

use rushdino_common::Result;

use crate::{
    engine::AgentEngine,
    experiments::{
        results::{
            by_model, duration_ms, DiffSummary, ExperimentResults, InputModelResults, InputResults,
            ModelResults, TrialResult,
        },
        Trial, TrialDir,
    },
    tracing::{
        cohort,
        rollup::{self, RollupFilter, RollupRow},
    },
    workspace_fork::{self, ApplyReport},
};

impl AgentEngine {
    /// `folders` maps Project ids to their folders, for the apply previews.
    pub async fn experiment_results(
        &self,
        experiment_id: &str,
        folders: &BTreeMap<String, PathBuf>,
    ) -> Result<ExperimentResults> {
        self.experiments.experiment(experiment_id).await?;
        let listed = self.experiments.models(experiment_id).await?;
        let mut all = Vec::new();
        let mut inputs = Vec::new();
        for input in self.trials.inputs(experiment_id).await? {
            let folder = input.project_id.as_ref().and_then(|id| folders.get(id));
            let mut results = Vec::new();
            for trial in self.trials.trials(&input.id).await? {
                let (result, rows) = self.trial_result(trial, folder.cloned()).await?;
                all.push((result.trial.model.clone(), rows));
                results.push((result.trial.model.clone(), result));
            }
            inputs.push(InputResults {
                input,
                models: by_model(&listed, results)
                    .into_iter()
                    .map(|(model, trials)| InputModelResults::of(model, trials))
                    .collect(),
            });
        }
        let models = by_model(&listed, all)
            .into_iter()
            .map(|(model, rows)| ModelResults {
                trials: rows.len(),
                figures: cohort::figures(&rows.into_iter().flatten().collect::<Vec<_>>()),
                model,
            })
            .collect();
        Ok(ExperimentResults {
            experiment_id: experiment_id.to_owned(),
            models,
            inputs,
        })
    }

    /// The Trial's figures and diff, with the trace rows they came from.
    pub(crate) async fn trial_result(
        &self,
        trial: Trial,
        folder: Option<PathBuf>,
    ) -> Result<(TrialResult, Vec<RollupRow>)> {
        let rows = self.trial_rows(&trial).await?;
        let result = TrialResult {
            figures: cohort::figures(&rows),
            duration_ms: duration_ms(&trial),
            diff: self.diff_summary(&trial.id, folder).await?,
            trial,
        };
        Ok((result, rows))
    }

    async fn trial_rows(&self, trial: &Trial) -> Result<Vec<RollupRow>> {
        rollup::rows(
            self.trials.pool(),
            &RollupFilter {
                conversation_id: Some(trial.conversation_id.clone()),
                ..Default::default()
            },
        )
        .await
    }

    async fn diff_summary(
        &self,
        trial_id: &str,
        folder: Option<PathBuf>,
    ) -> Result<Option<DiffSummary>> {
        let dir = TrialDir::new(&self.trials_dir, trial_id);
        if !dir.has_diff() {
            return Ok(None);
        }
        let diff = dir.diff()?;
        let preview = match folder.filter(|path| path.is_dir()) {
            Some(folder) => {
                let diff = diff.clone();
                Some(
                    workspace_fork::blocking(move || workspace_fork::preview(&folder, &diff))
                        .await?,
                )
            }
            None => None::<ApplyReport>,
        };
        Ok(Some(DiffSummary::of(&diff, preview)))
    }
}
