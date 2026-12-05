//! Unified turn launch and steering helper shared across Build, Research, Design, and Office.

use std::path::PathBuf;

use serde_json::{json, Value};

use rushdino_common::{AppError, Result};

use crate::{
    run_operations::{start_http_run_in, StartRunInput, SteeringInput},
    runtime_state::RuntimeState,
};

pub(crate) struct SpaceTurnInput {
    pub conversation_id: String,
    pub message: String,
    pub prompt: String,
    pub steering: Option<SteeringInput>,
    pub skill_name: &'static str,
    pub mission_id: Option<String>,
    pub fenced_folder: Option<PathBuf>,
    pub memory_project_id: Option<String>,
}

pub(crate) struct SpaceTurnOutcome {
    pub run: Value,
    pub steered: bool,
}

pub(crate) fn require_turn_message(raw: &str) -> Result<&str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::Validation("message is required".into()));
    }
    Ok(trimmed)
}

/// Starts a fresh Space turn (pinning any fenced folder and memory project) or steers an active run.
pub(crate) async fn submit_or_steer_turn(
    runtime: &RuntimeState,
    operator_id: &str,
    input: SpaceTurnInput,
) -> Result<SpaceTurnOutcome> {
    if let Some(steering) = input.steering {
        let request_id = steering.request_id_or_new();
        let snapshot = runtime
            .engine()?
            .steer_run(&steering.run_id, &request_id, &input.message)
            .await?;
        let run_id = snapshot.id.clone();
        return Ok(SpaceTurnOutcome {
            run: serde_json::to_value(snapshot).unwrap_or(json!({ "id": run_id })),
            steered: true,
        });
    }

    if let (Some(mission_id), Some(folder)) = (&input.mission_id, &input.fenced_folder) {
        rushdino_agent::mission_folders::pin(runtime.pool().as_ref(), mission_id, folder).await?;
    }
    if let (Some(mission_id), Some(project_id)) = (&input.mission_id, &input.memory_project_id) {
        rushdino_agent::memory_scope::set_project(
            runtime.pool().as_ref(),
            mission_id,
            Some(project_id),
        )
        .await?;
    }

    let run = start_http_run_in(
        runtime,
        operator_id,
        StartRunInput {
            message: input.prompt,
            conversation_id: Some(input.conversation_id),
            session_id: None,
            profile_id: None,
            model: None,
            thinking_mode: None,
            skill_names: vec![input.skill_name.to_owned()],
        },
        input.mission_id,
    )
    .await?;
    let id = run.id.clone();
    Ok(SpaceTurnOutcome {
        run: serde_json::to_value(run).unwrap_or(json!({ "id": id })),
        steered: false,
    })
}
