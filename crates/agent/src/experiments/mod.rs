//! Experiments and their Variants (ADR 0007).
pub mod judge;
pub mod promotion;
mod promotion_store;
pub mod results;
mod store;
mod suites;
mod trial_dir;
mod trial_home;
pub mod trial_tools;
mod trials;
mod verdicts;

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;

use rushdino_common::digest::sha256_hex;
use serde::{Deserialize, Serialize};

use rushdino_common::{AppError, RefusalKind, Result};

use crate::{tracing::breakdown::PrefixTokens, workspace_fork::Limits};

pub(crate) use store::store_in_use;
pub use store::{Experiment, ExperimentStore, VariantRecord};
pub use suites::{
    seed_skill_suites, ScheduleUpdate, SkillEvalRun, SkillEvals, Suite, SuiteInput, SuiteRun,
    SuiteSchedule, SuiteStore, SuiteVersion, WebFixture,
};
pub use trial_dir::{trials_dir, TrialDir};
pub(crate) use trial_home::TrialHome;
pub use trials::{Trial, TrialInput, TrialStore};
pub use verdicts::{Judgement, Verdict, VerdictRequest};

/// Trials cannot invoke external operators or read skills outside their frozen subset.
pub const TRIAL_BLOCKED_TOOLS: [&str; 7] = [
    "coding_agent",
    "image",
    "request_user_input",
    "skill_search",
    "skill_load",
    "studio",
    "studio_action",
];

pub const CODE_TOOL_BLOCKED: &str = "variant_tool_blocked";
pub const CODE_UNKNOWN_REFERENCE: &str = "variant_unknown_reference";
pub const CODE_VARIANT_IN_USE: &str = "variant_in_use";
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

/// What the operator asks for; `None` subsets mean everything available.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VariantRequest {
    pub profile_id: Option<String>,
    pub model: Option<String>,
    #[serde(default)]
    pub prompt: PromptOverrides,
    pub skills: Option<Vec<String>>,
    pub tools: Option<Vec<String>>,
    pub agents: Option<Vec<String>>,
    #[serde(default)]
    pub compaction: CompactionRequest,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PromptOverrides {
    /// Replaces the agent prompt (`BOOTSTRAP.md` / `AGENTS.md`) in L1.
    pub agent_prompt: Option<String>,
    /// Replaces the `USER.md` summary in L3.
    pub user_preferences: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CompactionRequest {
    pub max_context_tokens: Option<usize>,
    pub threshold: Option<f64>,
    pub keep_recent: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactionSettings {
    pub max_context_tokens: usize,
    pub threshold: f64,
    pub keep_recent: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VariantModel {
    pub profile_id: String,
    pub model: String,
}

/// A Variant with every default resolved; its content identifies it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VariantSpec {
    pub model: VariantModel,
    pub prompt: PromptOverrides,
    /// Sorted, deduplicated.
    #[serde(deserialize_with = "normalize_legacy_skill_names")]
    pub skills: Vec<String>,
    #[serde(deserialize_with = "normalize_legacy_tool_names")]
    pub tools: Vec<String>,
    pub agents: Vec<String>,
    pub compaction: CompactionSettings,
}

fn normalize_legacy_tool_names<'de, D>(
    deserializer: D,
) -> std::result::Result<Vec<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let tools = Vec::<String>::deserialize(deserializer)?;
    Ok(tools
        .into_iter()
        .map(|tool| {
            if tool == "plan" {
                "workflow".to_owned()
            } else {
                tool
            }
        })
        .collect())
}

fn normalize_legacy_skill_names<'de, D>(
    deserializer: D,
) -> std::result::Result<Vec<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let skills = Vec::<String>::deserialize(deserializer)?;
    Ok(skills
        .into_iter()
        .map(|skill| {
            if skill == "plan-orchestration" {
                "workflow-orchestration".to_owned()
            } else {
                skill
            }
        })
        .collect())
}

impl VariantSpec {
    /// Covers the spec and the prompt snapshot it resolved to.
    pub fn digest(&self, snapshot_digest: &str) -> String {
        let bytes = serde_json::to_vec(&(self, snapshot_digest)).expect("variant spec serializes");
        sha256_hex(bytes)
    }
}

pub fn variant_id(digest: &str) -> String {
    format!("var_{}", &digest[..24])
}

/// Sorted, deduplicated `requested`, or all of `available` when `None`;
/// names missing from `available` are reported as unknown `kind`.
pub(crate) fn subset(
    kind: &str,
    requested: Option<&[String]>,
    available: &[String],
) -> Result<Vec<String>> {
    let Some(requested) = requested else {
        let mut all = available.to_vec();
        all.sort();
        all.dedup();
        return Ok(all);
    };
    let mut names: Vec<String> = requested.iter().map(|n| n.trim().to_owned()).collect();
    names.sort();
    names.dedup();
    let missing: Vec<String> = names
        .iter()
        .filter(|name| !available.contains(name))
        .cloned()
        .collect();
    if !missing.is_empty() {
        return Err(unknown_reference(kind, &missing));
    }
    Ok(names)
}

pub(crate) fn compaction_settings(
    request: &CompactionRequest,
    live: &crate::engine::AgentConfig,
) -> Result<CompactionSettings> {
    let settings = CompactionSettings {
        max_context_tokens: request
            .max_context_tokens
            .unwrap_or(live.max_context_tokens),
        threshold: request.threshold.unwrap_or(live.compaction.threshold),
        keep_recent: request.keep_recent.unwrap_or(live.compaction.keep_recent),
    };
    if settings.max_context_tokens < 1_000 {
        return Err(AppError::Validation(
            "compaction.maxContextTokens must be at least 1000".to_owned(),
        ));
    }
    if !(settings.threshold > 0.0 && settings.threshold <= 1.0) {
        return Err(AppError::Validation(
            "compaction.threshold must be in (0, 1]".to_owned(),
        ));
    }
    if !(settings.keep_recent > 0.0 && settings.keep_recent < settings.threshold) {
        return Err(AppError::Validation(
            "compaction.keepRecent must be in (0, threshold)".to_owned(),
        ));
    }
    Ok(settings)
}

/// A Variant as the API returns it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VariantView {
    pub id: String,
    pub name: String,
    pub digest: String,
    pub epoch_id: String,
    pub snapshot_digest: String,
    pub tool_digest: String,
    pub spec: VariantSpec,
    pub tokens: PrefixTokens,
    pub used_at: Option<String>,
    pub archived_at: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VariantDelta {
    pub variant_id: String,
    pub name: String,
    /// This Variant minus the other one.
    pub tokens: PrefixTokens,
}

/// Response to creating or editing a Variant.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VariantSaved {
    pub variant: VariantView,
    /// False when identical content already existed in the Experiment.
    pub created: bool,
    /// This Variant minus the live default prompt.
    pub delta_from_default: PrefixTokens,
    /// Against every other active Variant in the Experiment.
    pub deltas: Vec<VariantDelta>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExperimentView {
    #[serde(flatten)]
    pub experiment: Experiment,
    pub variants: Vec<VariantView>,
}
