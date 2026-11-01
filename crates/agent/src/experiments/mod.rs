//! Experiments: the same inputs run with several models through the current harness (ADR 0007).
pub mod cli_fixtures;
pub mod results;
mod store;
mod suites;
mod trial_dir;
mod trial_home;
pub mod trial_tools;
mod trials;

use serde::{Deserialize, Serialize};

use rushdino_common::{AppError, RefusalKind};

use crate::workspace_fork::Limits;

pub use store::{Experiment, ExperimentStore};
pub use suites::{
    seed_skill_suites, ScheduleUpdate, SkillEvalRun, SkillEvals, Suite, SuiteInput, SuiteRun,
    SuiteSchedule, SuiteStore, SuiteVersion, WebFixture,
};
pub use trial_dir::{trials_dir, TrialDir};
pub(crate) use trial_home::TrialHome;
pub use trials::{Trial, TrialInput, TrialStore};

pub const CODE_UNKNOWN_REFERENCE: &str = "experiment_unknown_reference";
pub const CODE_EXPERIMENT_ARCHIVED: &str = "experiment_archived";
pub const CODE_SUITE_ARCHIVED: &str = "suite_archived";

pub fn workspace_limits(settings: &rushdino_common::config::ExperimentsConfig) -> Limits {
    Limits {
        max_bytes: settings.max_workspace_bytes,
        max_files: settings.max_workspace_files,
    }
}

pub(crate) fn refused(kind: RefusalKind, code: &'static str, message: String) -> AppError {
    AppError::Refused {
        kind,
        code,
        message,
    }
}

pub fn unknown_reference(kind: &str, names: &[String]) -> AppError {
    refused(
        RefusalKind::Invalid,
        CODE_UNKNOWN_REFERENCE,
        format!("unknown {kind}: {}", names.join(", ")),
    )
}

/// A model a Trial runs: a provider profile and one of its models.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExperimentModel {
    pub profile_id: String,
    pub model: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExperimentView {
    #[serde(flatten)]
    pub experiment: Experiment,
    /// In the order the operator listed them.
    pub models: Vec<ExperimentModel>,
}
