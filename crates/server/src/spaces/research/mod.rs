//! Domain queries, run/metric validation, and paper recording for the Research Space
//! (`builtin:research`, docs/features/research.md).

mod experiments;
mod projects;
mod runs_papers;

use std::collections::{BTreeMap, HashMap};

use chrono::{SecondsFormat, Utc};

use rushdino_agent::RunListFilter;
use rushdino_common::{AppError, Result};

pub(crate) use experiments::{
    create_experiment_branch, create_experiment_row, current_branch, delete_experiment_row,
    ensure_project_free, load_experiment_in, mark_experiment_running_if_planned, touch_experiment,
    EXPERIMENT_STATUSES,
};
pub use experiments::{
    get_experiment_detail, list_experiment_rows_from, update_experiment_row, ResearchExperiment,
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

#[cfg(test)]
use runs_papers::{apply_run_input, RunFields};

pub(crate) fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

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

pub(crate) fn is_active_run(state: rushdino_agent::RunState) -> bool {
    matches!(
        state,
        rushdino_agent::RunState::Queued
            | rushdino_agent::RunState::Running
            | rushdino_agent::RunState::AwaitingApproval
            | rushdino_agent::RunState::AwaitingInput
    )
}

pub(crate) async fn active_runs_map_from(
    runtime: &rushdino_agent::AgentRuntime,
) -> HashMap<String, (String, String)> {
    let Ok(runs) = runtime
        .list_runs(RunListFilter {
            limit: 100,
            ..Default::default()
        })
        .await
    else {
        return HashMap::new();
    };
    let mut map = HashMap::new();
    for run in runs {
        if is_active_run(run.state) {
            if let Some(conversation_id) = run.conversation_id {
                map.entry(conversation_id)
                    .or_insert_with(|| (run.id, format!("{:?}", run.state).to_ascii_lowercase()));
            }
        }
    }
    map
}

#[cfg(test)]
#[path = "research_tests.rs"]
mod tests;
