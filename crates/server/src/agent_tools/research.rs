//! Operational tool for the Research Space (`builtin:research`).

use std::{collections::BTreeMap, sync::Arc};

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use rushdino_agent::{AgentRuntime, ToolContext, ToolMetadata, TypedTool};
use rushdino_common::{AppError, Result};

use super::require_non_empty;
use crate::spaces::research::{
    CreatePaperRequest, ResearchStore, RunInput, UpdateExperimentRequest,
};

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ResearchAction {
    ListProjects,
    GetProject,
    ListExperiments,
    GetExperiment,
    UpdateExperiment,
    DeleteExperiment,
    CreateRun,
    UpdateRun,
    CreatePaper,
    DeletePaper,
}

#[derive(Deserialize, JsonSchema)]
pub struct ResearchSpaceArgs {
    /// Research Space operation to run
    pub action: ResearchAction,
    /// Project, experiment, or run identifier
    pub id: Option<String>,
    /// Research project id
    pub project_id: Option<String>,
    /// Research experiment id
    pub experiment_id: Option<String>,
    /// Filter or next status
    pub status: Option<String>,
    /// Title
    pub title: Option<String>,
    /// Summary text
    pub summary: Option<String>,
    /// Research experiment hypothesis
    pub hypothesis: Option<String>,
    /// Research experiment command
    pub command: Option<String>,
    /// Research run label
    pub label: Option<String>,
    /// Research run backend
    pub backend: Option<String>,
    /// Completed sessions count (`create_run`/`update_run`)
    #[serde(alias = "sessionsDone")]
    pub done: Option<i64>,
    /// Total sessions count (`create_run`/`update_run`)
    #[serde(alias = "sessionsTotal")]
    pub total: Option<i64>,
    /// Map of metric name -> float or null (`create_run`/`update_run`)
    pub metrics: Option<Map<String, Value>>,
    /// Metric series points
    pub series: Option<Vec<f64>>,
    /// Paper source
    pub source: Option<String>,
    /// Paper link
    pub url: Option<String>,
    /// Paper excerpt
    pub quote: Option<String>,
}

pub struct ResearchSpaceTool {
    store: ResearchStore,
    runtime: Arc<AgentRuntime>,
    background_processes: Arc<rushdino_agent::background_processes::BackgroundProcesses>,
}

impl ResearchSpaceTool {
    pub(crate) fn new(
        store: ResearchStore,
        runtime: Arc<AgentRuntime>,
        background_processes: Arc<rushdino_agent::background_processes::BackgroundProcesses>,
    ) -> Self {
        Self {
            store,
            runtime,
            background_processes,
        }
    }
}

#[async_trait]
impl TypedTool for ResearchSpaceTool {
    type Args = ResearchSpaceArgs;
    type Output = Value;

    fn name(&self) -> &str {
        "research_space"
    }

    fn description(&self) -> &str {
        "Inspect, update, and clean up Research Space projects, experiments, runs, and papers."
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::space("research", "research_space")
    }

    async fn call(&self, _ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        match args.action {
            ResearchAction::ListProjects => {
                let items = self.store.list_projects().await?;
                Ok(json!({ "items": items }))
            }
            ResearchAction::GetProject => {
                let id = require_non_empty(args.id, "id")?;
                self.store.get_project(self.runtime.as_ref(), &id).await
            }
            ResearchAction::ListExperiments => {
                let items = self
                    .store
                    .list_experiments(
                        self.runtime.as_ref(),
                        args.project_id.as_deref(),
                        args.status.as_deref(),
                    )
                    .await?;
                Ok(json!({ "items": items }))
            }
            ResearchAction::GetExperiment => {
                let id = require_non_empty(args.id, "id")?;
                self.store.get_experiment(self.runtime.as_ref(), &id).await
            }
            ResearchAction::UpdateExperiment => {
                let id = require_non_empty(args.id, "id")?;
                let updated = self
                    .store
                    .update_experiment(
                        self.runtime.as_ref(),
                        &id,
                        UpdateExperimentRequest {
                            title: args.title,
                            status: args.status,
                            hypothesis: args.hypothesis,
                            command: args.command,
                            summary: args.summary,
                        },
                    )
                    .await?;
                Ok(json!(updated))
            }
            ResearchAction::CreateRun => {
                let id = require_non_empty(args.experiment_id, "experiment_id")
                    .or_else(|_| require_non_empty(args.id, "id"))?;
                let input = parse_run_input(
                    args.label,
                    args.backend,
                    args.status,
                    args.done,
                    args.total,
                    args.metrics,
                    args.series,
                )?;
                let run = self.store.create_run(&id, input).await?;
                Ok(json!(run))
            }
            ResearchAction::UpdateRun => {
                let id = require_non_empty(args.id, "id")?;
                let input = parse_run_input(
                    args.label,
                    args.backend,
                    args.status,
                    args.done,
                    args.total,
                    args.metrics,
                    args.series,
                )?;
                let run = self.store.update_run(&id, input).await?;
                Ok(json!(run))
            }
            ResearchAction::CreatePaper => {
                let project_id = require_non_empty(args.project_id, "project_id")?;
                let title = require_non_empty(args.title, "title")?;
                let paper = self
                    .store
                    .create_paper(
                        &project_id,
                        CreatePaperRequest {
                            title,
                            source: args.source,
                            url: args.url,
                            quote: args.quote,
                            experiment_id: args.experiment_id,
                        },
                    )
                    .await?;
                Ok(json!(paper))
            }
            ResearchAction::DeleteExperiment => {
                let id = require_non_empty(args.id, "id")?;
                self.store
                    .delete_experiment(self.background_processes.as_ref(), &id)
                    .await?;
                Ok(json!({ "deleted": true, "id": id }))
            }
            ResearchAction::DeletePaper => {
                let id = require_non_empty(args.id, "id")?;
                self.store.delete_paper(&id).await?;
                Ok(json!({ "deleted": true, "id": id }))
            }
        }
    }
}

fn parse_run_input(
    label: Option<String>,
    backend: Option<String>,
    status: Option<String>,
    sessions_done: Option<i64>,
    sessions_total: Option<i64>,
    raw_metrics: Option<Map<String, Value>>,
    series: Option<Vec<f64>>,
) -> Result<RunInput> {
    let metrics = raw_metrics
        .map(|map| {
            let mut parsed = BTreeMap::new();
            for (k, v) in map {
                let val = match v {
                    Value::Null => None,
                    Value::Number(num) => Some(num.as_f64().ok_or_else(|| {
                        AppError::Validation(format!("metric `{k}` must be a finite number"))
                    })?),
                    _ => {
                        return Err(AppError::Validation(format!(
                            "metric `{k}` must be a number or null"
                        )));
                    }
                };
                parsed.insert(k, val);
            }
            Ok::<_, AppError>(parsed)
        })
        .transpose()?;
    Ok(RunInput {
        label,
        backend,
        status,
        sessions_done,
        sessions_total,
        metrics,
        series,
    })
}

#[cfg(test)]
#[path = "research_tests.rs"]
mod tests;
