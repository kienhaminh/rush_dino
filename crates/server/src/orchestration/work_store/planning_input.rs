//! Deterministic planner input built from the Work's immutable admission snapshot.
//! It carries no secrets, absolute paths or executable configuration.
use super::StoreError;
use rushdino_common::{PilotBudget, PilotWorkspace};
use serde_json::{json, Value};

/// Planner inputs larger than this are refused before any reservation is made.
const MAX_PLANNER_INPUT_BYTES: usize = 1024 * 1024;

pub(super) struct PlannerInput<'a> {
    pub work_id: &'a str,
    pub ordinal: u32,
    pub base_revision_id: Option<&'a str>,
    pub request: &'a str,
    pub objective: Option<&'a str>,
    pub criteria: &'a [String],
    pub workspace: &'a PilotWorkspace,
    pub budget: &'a PilotBudget,
    pub deadline: &'a str,
    pub token_limit: u64,
    pub requested_model: Option<&'a str>,
    pub repair: Option<&'a Value>,
}

pub(super) fn render(input: &PlannerInput<'_>) -> Result<(String, String), StoreError> {
    let criteria: Vec<_> = input
        .criteria
        .iter()
        .enumerate()
        .map(|(i, text)| json!({"ref": format!("criterion:{i}"), "text": text}))
        .collect();
    let value = json!({
        "protocolVersion": 1,
        "workId": input.work_id,
        "attemptOrdinal": input.ordinal,
        "baseRevisionId": input.base_revision_id,
        "objectiveRef": if input.objective.is_some() { "work.objective" } else { "work.request" },
        "request": input.request,
        "objective": input.objective,
        "criteria": criteria,
        "approvedTests": input.workspace.tests.iter().map(|t| &t.id).collect::<Vec<_>>(),
        "editablePaths": input.workspace.editable_paths,
        "requiredInputs": input.workspace.required_inputs,
        "limits": {
            "maxPlanNodes": input.budget.max_plan_nodes,
            "maxAttempts": input.budget.max_attempts,
            "maxPlanningAttempts": input.budget.max_planning_attempts,
            "deadline": input.deadline,
            "tokenLimit": input.token_limit,
        },
        "requestedModel": input.requested_model,
        "repair": input.repair,
    });
    let text = value.to_string();
    if text.len() > MAX_PLANNER_INPUT_BYTES {
        return Err(StoreError::invalid("planner_input_too_large"));
    }
    let digest = rushdino_common::orchestration::command_digest("planner_input_v1", &value)
        .map_err(|_| StoreError::invalid("planner_input_invalid"))?;
    Ok((text, digest))
}
