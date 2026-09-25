//! Plan schema v1 and the bounded planner reply envelope.
//!
//! A plan is untrusted model output. It has no argv, shell or environment field;
//! verification commands are referenced only by approved workspace test IDs.
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::FixtureModel;

const MAX_REPLY_BYTES: usize = 65_536;
pub const MAX_PLAN_DIAGNOSTICS: usize = 32;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlanV1 {
    pub schema_version: u32,
    pub objective_ref: String,
    pub criteria_refs: Vec<String>,
    pub nodes: Vec<PlanNode>,
    pub limits: PlanLimits,
    pub completion_policy: CompletionPolicy,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlanNode {
    pub id: String,
    pub role: PlanRole,
    #[serde(default)]
    pub depends_on: Vec<String>,
    pub instructions: String,
    pub requirements: TaskRequirements,
    #[serde(default)]
    pub inputs: Vec<String>,
    #[serde(default)]
    pub outputs: Vec<String>,
    pub timeout_seconds: u64,
    pub max_attempts: u32,
    #[serde(default)]
    pub test_refs: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum PlanRole {
    Code,
    Test,
    Review,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TaskRequirements {
    #[serde(default)]
    pub model: Option<String>,
    pub effort: PlanEffort,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PlanEffort {
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlanLimits {
    pub max_replans: u32,
    pub max_repair_attempts: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CompletionPolicy {
    pub required_stages: Vec<PlanRole>,
    pub require_all_criteria: bool,
}

/// A typed, content-free validation finding. `path` uses indices, never plan text.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct PlanDiagnostic {
    pub code: &'static str,
    pub path: String,
}

impl PlanDiagnostic {
    pub fn new(code: &'static str, path: impl Into<String>) -> Self {
        Self {
            code,
            path: path.into(),
        }
    }
}

/// Strict planner protocol envelope. The plan stays a JSON value so a malformed
/// plan produces typed diagnostics instead of an opaque reply error.
#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlannerReply {
    pub protocol_version: u32,
    #[serde(default)]
    pub effective_model: Option<FixtureModel>,
    #[serde(default)]
    pub actual_tokens: Option<u64>,
    #[serde(default)]
    pub actual_cost_usd: Option<f64>,
    pub plan: Value,
}

pub fn parse_planner_reply(bytes: &[u8]) -> Result<PlannerReply, &'static str> {
    if bytes.len() > MAX_REPLY_BYTES {
        return Err("planner_reply_too_large");
    }
    let reply: PlannerReply = serde_json::from_slice(bytes).map_err(|_| "invalid_planner_reply")?;
    if reply.protocol_version != 1
        || reply
            .actual_tokens
            .is_some_and(|tokens| tokens > i64::MAX as u64)
        || reply
            .actual_cost_usd
            .is_some_and(|cost| !cost.is_finite() || cost < 0.0)
    {
        return Err("invalid_planner_reply");
    }
    Ok(reply)
}

/// Keys that would turn a plan into process configuration. They are rejected
/// with their own code before typed parsing reports a generic malformed plan.
const FORBIDDEN_KEYS: [&str; 8] = [
    "command",
    "argv",
    "shell",
    "script",
    "cmd",
    "exec",
    "env",
    "executable",
];

/// Parse untrusted plan JSON into the typed schema, reporting forbidden command
/// fields separately from malformed structure.
pub fn parse_plan(value: &Value) -> Result<PlanV1, Vec<PlanDiagnostic>> {
    let mut diagnostics = Vec::new();
    find_forbidden(value, "plan", 0, &mut diagnostics);
    if !diagnostics.is_empty() {
        diagnostics.truncate(MAX_PLAN_DIAGNOSTICS);
        return Err(diagnostics);
    }
    if value.get("schemaVersion").and_then(Value::as_u64) != Some(1) {
        return Err(vec![PlanDiagnostic::new(
            "unsupported_plan_schema",
            "plan.schemaVersion",
        )]);
    }
    serde_json::from_value(value.clone())
        .map_err(|_| vec![PlanDiagnostic::new("plan_malformed", "plan")])
}

fn find_forbidden(value: &Value, path: &str, depth: usize, out: &mut Vec<PlanDiagnostic>) {
    if depth > 16 {
        out.push(PlanDiagnostic::new("plan_malformed", path));
        return;
    }
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                if FORBIDDEN_KEYS.contains(&key.to_ascii_lowercase().as_str()) {
                    out.push(PlanDiagnostic::new("forbidden_command", path));
                    continue;
                }
                // Keys are untrusted; only known schema keys are echoed in paths.
                let segment = if is_schema_key(key) { key } else { "?" };
                find_forbidden(child, &format!("{path}.{segment}"), depth + 1, out);
            }
        }
        Value::Array(items) => {
            for (index, child) in items.iter().enumerate() {
                find_forbidden(child, &format!("{path}[{index}]"), depth + 1, out);
            }
        }
        _ => {}
    }
}

fn is_schema_key(key: &str) -> bool {
    matches!(
        key,
        "schemaVersion"
            | "objectiveRef"
            | "criteriaRefs"
            | "nodes"
            | "limits"
            | "completionPolicy"
            | "id"
            | "role"
            | "dependsOn"
            | "instructions"
            | "requirements"
            | "inputs"
            | "outputs"
            | "timeoutSeconds"
            | "maxAttempts"
            | "testRefs"
            | "model"
            | "effort"
            | "maxReplans"
            | "maxRepairAttempts"
            | "requiredStages"
            | "requireAllCriteria"
    )
}

/// Digest of the canonical typed serialization; field order is fixed by the schema.
pub fn plan_digest(plan: &PlanV1) -> Result<String, serde_json::Error> {
    super::command_digest("plan_v1", plan)
}
