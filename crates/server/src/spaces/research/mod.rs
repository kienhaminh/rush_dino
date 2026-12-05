//! Domain queries, run/metric validation, and paper recording for the Research Space
//! (`builtin:research`, docs/features/research.md).

mod experiments;
mod projects;
mod runs_papers;

use std::{collections::BTreeMap, path::Path, sync::Arc};

use rushdino_agent::{background_processes::BackgroundProcesses, AgentRuntime};
use rushdino_common::{AppError, Result};
use serde_json::Value;
use sqlx::SqlitePool;

use crate::{
    runtime_state::RuntimeState,
    spaces::{current_git_branch_async, project_source},
};

pub(crate) use super::{
    active_runs_map_from, current_git_branch as current_branch, is_active_run, now_iso,
};
pub(crate) use experiments::{
    create_research_experiment, delete_experiment_row, load_experiment_project_id,
    send_research_experiment_message,
};
pub use experiments::{
    get_experiment_detail, list_experiment_rows_from, update_experiment_row,
    CreateExperimentRequest, ResearchExperiment, SendExperimentMessageRequest,
    UpdateExperimentRequest,
};
pub(crate) use projects::{
    create_project_row, delete_project_row, load_project, update_project_row,
};
pub use projects::{get_project_detail, load_projects, ResearchProject};
pub(crate) use runs_papers::delete_paper_row;
pub use runs_papers::{
    create_paper_row, create_run_row, update_run_row, CreatePaperRequest, ResearchPaper,
    ResearchRun, RunInput,
};

#[derive(Clone)]
pub(crate) struct ResearchStore {
    pool: Arc<SqlitePool>,
}

impl ResearchStore {
    pub(crate) fn new(pool: Arc<SqlitePool>) -> Self {
        Self { pool }
    }

    pub(crate) fn pool(&self) -> &SqlitePool {
        self.pool.as_ref()
    }

    pub(crate) async fn list_projects(&self) -> Result<Vec<ResearchProject>> {
        load_projects(self.pool(), None).await
    }

    pub(crate) async fn create_project(
        &self,
        runtime_home: &Path,
        raw_path: &str,
        raw_name: Option<&str>,
        raw_primary_metric: Option<&str>,
    ) -> Result<ResearchProject> {
        let folder =
            project_source::validate_folder(raw_path.trim(), runtime_home, dirs::home_dir().as_deref())?;
        let name = match raw_name.map(str::trim).filter(|s| !s.is_empty()) {
            Some(name) => short_label(name, "project name", 120)?,
            None => folder
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("project")
                .to_owned(),
        };
        let primary_metric = match raw_primary_metric {
            Some(metric) => short_label(metric, "primary metric", 40)?,
            None => "success".to_owned(),
        };
        let path_str = folder.to_string_lossy().into_owned();
        let branch = current_git_branch_async(folder).await;
        create_project_row(self.pool(), &name, &path_str, &branch, &primary_metric).await
    }

    pub(crate) async fn get_project(&self, runtime: &AgentRuntime, id: &str) -> Result<Value> {
        get_project_detail(self.pool(), runtime, id).await
    }

    pub(crate) async fn update_project(
        &self,
        id: &str,
        raw_name: Option<&str>,
        raw_primary_metric: Option<&str>,
    ) -> Result<ResearchProject> {
        let current = load_project(self.pool(), id).await?;
        let name = match raw_name {
            Some(name) => short_label(name, "project name", 120)?,
            None => current.name,
        };
        let metric = match raw_primary_metric {
            Some(metric) => short_label(metric, "primary metric", 40)?,
            None => current.primary_metric,
        };
        update_project_row(self.pool(), id, &name, &metric).await
    }

    pub(crate) async fn delete_project(
        &self,
        background_processes: &BackgroundProcesses,
        id: &str,
    ) -> Result<()> {
        delete_project_row(self.pool(), background_processes, id).await
    }

    pub(crate) async fn list_experiments(
        &self,
        runtime: &AgentRuntime,
        project_id: Option<&str>,
        status: Option<&str>,
    ) -> Result<Vec<ResearchExperiment>> {
        list_experiment_rows_from(self.pool(), runtime, project_id, status).await
    }

    pub(crate) async fn create_experiment(
        &self,
        runtime: &RuntimeState,
        operator_id: &str,
        payload: CreateExperimentRequest,
    ) -> Result<ResearchExperiment> {
        create_research_experiment(runtime, operator_id, payload).await
    }

    pub(crate) async fn get_experiment(
        &self,
        runtime: &AgentRuntime,
        id: &str,
    ) -> Result<Value> {
        get_experiment_detail(&self.pool, runtime, id).await
    }

    pub(crate) async fn update_experiment(
        &self,
        runtime: &AgentRuntime,
        id: &str,
        req: UpdateExperimentRequest,
    ) -> Result<ResearchExperiment> {
        update_experiment_row(self.pool(), runtime, id, req).await
    }

    pub(crate) async fn delete_experiment(
        &self,
        background_processes: &BackgroundProcesses,
        id: &str,
    ) -> Result<()> {
        delete_experiment_row(self.pool(), background_processes, id).await
    }

    pub(crate) async fn send_experiment_message(
        &self,
        runtime: &RuntimeState,
        operator_id: &str,
        id: &str,
        payload: SendExperimentMessageRequest,
    ) -> Result<Value> {
        send_research_experiment_message(runtime, operator_id, id, payload).await
    }

    pub(crate) async fn create_run(&self, experiment_id: &str, input: RunInput) -> Result<ResearchRun> {
        create_run_row(self.pool(), experiment_id, input).await
    }

    pub(crate) async fn update_run(&self, id: &str, input: RunInput) -> Result<ResearchRun> {
        update_run_row(self.pool(), id, input).await
    }

    pub(crate) async fn create_paper(
        &self,
        project_id: &str,
        req: CreatePaperRequest,
    ) -> Result<ResearchPaper> {
        create_paper_row(self.pool(), project_id, req).await
    }

    pub(crate) async fn delete_paper(&self, id: &str) -> Result<()> {
        delete_paper_row(self.pool(), id).await
    }
}

#[cfg(test)]
use runs_papers::{apply_run_input, RunFields};

/// A short single-line label (run label, backend, metric name, source line).
pub(crate) fn short_label(raw: &str, field: &str, max: usize) -> Result<String> {
    let value = raw.trim();
    if value.is_empty() || value.chars().count() > max || value.chars().any(char::is_control) {
        return Err(AppError::Validation(format!(
            "{field} must be 1-{max} characters on one line"
        )));
    }
    Ok(value.to_owned())
}

pub(crate) fn checked_status(raw: &str, allowed: &[&str], kind: &str) -> Result<String> {
    let value = raw.trim().to_ascii_lowercase();
    if allowed.contains(&value.as_str()) {
        Ok(value)
    } else {
        Err(AppError::Validation(format!(
            "invalid {kind} status `{value}`; use one of {}",
            allowed.join(", ")
        )))
    }
}

pub(crate) fn parse_metrics(raw: &str) -> BTreeMap<String, f64> {
    serde_json::from_str(raw).unwrap_or_default()
}

pub(crate) fn parse_series(raw: &str) -> Vec<f64> {
    serde_json::from_str(raw).unwrap_or_default()
}

#[cfg(test)]
#[path = "research_tests.rs"]
mod tests;
