//! Immutable authority-owned evidence, published before SQLite result registration.
mod io;
mod manifest;
mod recovery;
use super::work_store::{
    NoLaunchProof, PlannerUsage, PlanningVerdict, ReservationSettlement, StoreError,
};
use rushdino_common::orchestration::{PlanDiagnostic, PlanV1};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub(super) const MAX_ARCHIVE_BYTES: usize = 4 * 1024 * 1024;
const ARCHIVE_SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ProcessIdentity {
    pub pid: u32,
    pub invocation_token: String,
    pub start_marker: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ResultArchive {
    pub schema_version: u32,
    pub archive_id: String,
    pub kind: ArchiveKind,
    pub invocation_id: String,
    pub owner_id: String,
    pub work_id: String,
    pub archived_at: String,
    pub process_identity: Option<ProcessIdentity>,
    pub result: Value,
    pub payload: ArchivePayload,
    #[serde(rename = "payloadDigest")]
    pub payload_digest: String,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ArchiveKind {
    Probe,
    Planning,
    Coding,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum ArchivePayload {
    Coding {
        settlement: ReservationSettlement,
        known: bool,
        no_launch: bool,
        candidate_id: Option<String>,
        candidate_digest: Option<String>,
    },
    Probe {
        settlement: ReservationSettlement,
        known: bool,
        no_launch: bool,
    },
    Planning {
        verdict: ArchivedPlanningVerdict,
        timeout_ms: u64,
    },
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "verdict", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum ArchivedPlanningVerdict {
    NoLaunch {
        code: String,
        proof: NoLaunchProof,
    },
    Unknown {
        code: String,
    },
    Stopped {
        code: String,
    },
    Rejected {
        code: String,
        plan_invalid: bool,
        diagnostics: Vec<ArchivedDiagnostic>,
        usage: ArchivedUsage,
        effective_model: Option<String>,
        proposal_digest: Option<String>,
    },
    Valid {
        plan: Box<PlanV1>,
        digest: String,
        usage: ArchivedUsage,
        effective_model: Option<String>,
        validated_remaining_seconds: u64,
    },
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ArchivedDiagnostic {
    code: String,
    path: String,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ArchivedUsage {
    pub(super) tokens: Option<u64>,
    pub(super) cost_usd: Option<f64>,
}

impl From<PlannerUsage> for ArchivedUsage {
    fn from(value: PlannerUsage) -> Self {
        Self {
            tokens: value.tokens,
            cost_usd: value.cost_usd,
        }
    }
}

impl ArchivedUsage {
    fn into_usage(self) -> PlannerUsage {
        PlannerUsage {
            tokens: self.tokens,
            cost_usd: self.cost_usd,
        }
    }
}

impl From<&PlanDiagnostic> for ArchivedDiagnostic {
    fn from(value: &PlanDiagnostic) -> Self {
        Self {
            code: value.code.to_owned(),
            path: value.path.clone(),
        }
    }
}

impl ArchivedDiagnostic {
    fn into_diagnostic(self) -> Result<PlanDiagnostic, StoreError> {
        let code = match self.code.as_str() {
            "code_stage_missing" => "code_stage_missing",
            "dependency_cycle" => "dependency_cycle",
            "dependency_missing" => "dependency_missing",
            "forbidden_command" => "forbidden_command",
            "output_provenance_ambiguous" => "output_provenance_ambiguous",
            "plan_empty" => "plan_empty",
            "plan_malformed" => "plan_malformed",
            "plan_not_serial" => "plan_not_serial",
            "plan_size_exceeded" => "plan_size_exceeded",
            "unsupported_plan_schema" => "unsupported_plan_schema",
            "review_stage_duplicate" => "review_stage_duplicate",
            "review_stage_missing" => "review_stage_missing",
            "stage_order_invalid" => "stage_order_invalid",
            "test_stage_missing" => "test_stage_missing",
            "test_ref_misplaced" => "test_ref_misplaced",
            "test_refs_missing" => "test_refs_missing",
            "test_ref_unapproved" => "test_ref_unapproved",
            "time_limit_exceeded" => "time_limit_exceeded",
            "objective_ref_invalid" => "objective_ref_invalid",
            "criteria_ref_unknown" => "criteria_ref_unknown",
            "criteria_downgraded" => "criteria_downgraded",
            "completion_policy_weakened" => "completion_policy_weakened",
            "replan_limit_invalid" => "replan_limit_invalid",
            "repair_limit_invalid" => "repair_limit_invalid",
            "instructions_invalid" => "instructions_invalid",
            "model_unsupported" => "model_unsupported",
            "attempt_limit_invalid" => "attempt_limit_invalid",
            "node_id_invalid" => "node_id_invalid",
            "node_id_duplicate" => "node_id_duplicate",
            "output_invalid" => "output_invalid",
            "input_unregistered" => "input_unregistered",
            "scope_forbidden" => "scope_forbidden",
            _ => return Err(StoreError::Corrupt("planning archive diagnostics")),
        };
        if self.path.len() > 1024 || self.path.chars().any(char::is_control) {
            return Err(StoreError::Corrupt("planning archive diagnostics"));
        }
        Ok(PlanDiagnostic::new(code, self.path))
    }
}

impl ArchivedPlanningVerdict {
    pub(super) fn from_verdict(verdict: &PlanningVerdict) -> Self {
        match verdict {
            PlanningVerdict::NoLaunch { code, proof } => Self::NoLaunch {
                code: (*code).to_owned(),
                proof: *proof,
            },
            PlanningVerdict::Unknown { code } => Self::Unknown {
                code: (*code).to_owned(),
            },
            PlanningVerdict::Stopped { code } => Self::Stopped {
                code: (*code).to_owned(),
            },
            PlanningVerdict::Rejected {
                code,
                plan_invalid,
                diagnostics,
                usage,
                effective_model,
                proposal_digest,
            } => Self::Rejected {
                code: (*code).to_owned(),
                plan_invalid: *plan_invalid,
                diagnostics: diagnostics.iter().map(ArchivedDiagnostic::from).collect(),
                usage: (*usage).into(),
                effective_model: effective_model.clone(),
                proposal_digest: proposal_digest.clone(),
            },
            PlanningVerdict::Valid {
                plan,
                digest,
                usage,
                effective_model,
                validated_remaining_seconds,
            } => Self::Valid {
                plan: plan.clone(),
                digest: digest.clone(),
                usage: (*usage).into(),
                effective_model: effective_model.clone(),
                validated_remaining_seconds: *validated_remaining_seconds,
            },
        }
    }

    pub(super) fn into_verdict(self) -> Result<PlanningVerdict, StoreError> {
        Ok(match self {
            Self::NoLaunch { code, proof } => PlanningVerdict::NoLaunch {
                code: valid_code(code)?,
                proof,
            },
            Self::Unknown { code } => PlanningVerdict::Unknown {
                code: valid_code(code)?,
            },
            Self::Stopped { code } => PlanningVerdict::Stopped {
                code: valid_code(code)?,
            },
            Self::Rejected {
                code,
                plan_invalid,
                diagnostics,
                usage,
                effective_model,
                proposal_digest,
            } => PlanningVerdict::Rejected {
                code: valid_code(code)?,
                plan_invalid,
                diagnostics: diagnostics
                    .into_iter()
                    .map(ArchivedDiagnostic::into_diagnostic)
                    .collect::<Result<_, _>>()?,
                usage: usage.into_usage(),
                effective_model,
                proposal_digest,
            },
            Self::Valid {
                plan,
                digest,
                usage,
                effective_model,
                validated_remaining_seconds,
            } => PlanningVerdict::Valid {
                plan,
                digest,
                usage: usage.into_usage(),
                effective_model,
                validated_remaining_seconds,
            },
        })
    }
}

fn valid_code(code: String) -> Result<String, StoreError> {
    if code.is_empty()
        || code.len() > 128
        || !code
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
    {
        return Err(StoreError::Corrupt("planning archive outcome"));
    }
    Ok(code)
}
