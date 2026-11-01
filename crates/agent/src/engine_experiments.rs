//! Creating Experiments and choosing the models their Trials compare (ADR 0007).
use rushdino_common::{AppError, RefusalKind, Result};

use crate::experiments::{
    refused, Experiment, ExperimentModel, ExperimentStore, ExperimentView, CODE_EXPERIMENT_ARCHIVED,
};

/// At least one model, each listed once, in the operator's order.
fn distinct_models(models: Vec<ExperimentModel>) -> Result<Vec<ExperimentModel>> {
    let mut distinct: Vec<ExperimentModel> = Vec::with_capacity(models.len());
    for model in models {
        if !distinct.contains(&model) {
            distinct.push(model);
        }
    }
    if distinct.is_empty() {
        return Err(AppError::Validation(
            "an experiment needs at least one model".to_owned(),
        ));
    }
    Ok(distinct)
}

impl crate::engine::AgentEngine {
    pub fn experiments(&self) -> &ExperimentStore {
        &self.experiments
    }

    pub async fn create_experiment(
        &self,
        name: &str,
        description: &str,
        models: Vec<ExperimentModel>,
    ) -> Result<ExperimentView> {
        let name = name.trim();
        if name.is_empty() {
            return Err(AppError::Validation(
                "experiment name is required".to_owned(),
            ));
        }
        let models = distinct_models(models)?;
        let experiment = self
            .experiments
            .create_experiment(name, description.trim(), &models)
            .await?;
        self.experiment_view(&experiment.id).await
    }

    pub async fn experiment_view(&self, experiment_id: &str) -> Result<ExperimentView> {
        Ok(ExperimentView {
            experiment: self.experiments.experiment(experiment_id).await?,
            models: self.experiments.models(experiment_id).await?,
        })
    }

    /// The Experiment, refused once archived.
    pub async fn active_experiment(&self, experiment_id: &str) -> Result<ExperimentView> {
        let view = self.experiment_view(experiment_id).await?;
        refuse_archived(&view.experiment)?;
        Ok(view)
    }

    /// Replaces the models later Trials run; finished Trials keep theirs.
    pub async fn set_experiment_models(
        &self,
        experiment_id: &str,
        models: Vec<ExperimentModel>,
    ) -> Result<ExperimentView> {
        refuse_archived(&self.experiments.experiment(experiment_id).await?)?;
        let models = distinct_models(models)?;
        self.experiments.set_models(experiment_id, &models).await?;
        self.experiment_view(experiment_id).await
    }
}

fn refuse_archived(experiment: &Experiment) -> Result<()> {
    match experiment.archived_at {
        Some(_) => Err(refused(
            RefusalKind::Conflict,
            CODE_EXPERIMENT_ARCHIVED,
            format!("experiment {} is archived", experiment.id),
        )),
        None => Ok(()),
    }
}
