//! Starting or steering a turn on a Space file's conversation, with its mission pinned to the
//! Space folder (docs/features/safety.md, Runtime guardrails).

use std::path::PathBuf;

use serde_json::{json, Value};

use rushdino_common::{AppError, Result};

use crate::{
    run_operations::{start_http_run_in_with_source, StartRunInput, SteeringInput},
    runtime_state::RuntimeState,
};

/// A fresh turn (`prompt`, pinned to `folder`, recalling the Space `space_id`'s memory) or, with
/// `steering`, a message for a running one.
pub(crate) enum FileTurn {
    Start {
        folder: PathBuf,
        space_id: String,
        request_id: Option<String>,
    },
    Steer(SteeringInput),
}

pub(crate) struct FileTurnOutcome {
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

/// Starts a turn on `conversation_id` under `mission_id`, pinning the mission to the Space folder
/// first, or steers the named running turn with `message`.
pub(crate) async fn submit_or_steer_turn(
    runtime: &RuntimeState,
    operator_id: &str,
    conversation_id: &str,
    mission_id: &str,
    prompt: String,
    operator_source: String,
    turn: FileTurn,
) -> Result<FileTurnOutcome> {
    let (folder, space_id, request_id) = match turn {
        FileTurn::Steer(steering) => {
            let target = runtime.agent_runtime().get_run(&steering.run_id).await?;
            if target.conversation_id.as_deref() != Some(conversation_id) {
                return Err(AppError::Validation(
                    "that run is not working on this file".into(),
                ));
            }
            let request_id = steering.request_id_or_new();
            let snapshot = runtime
                .engine()?
                .steer_run_with_operator_source(
                    &steering.run_id,
                    &request_id,
                    &prompt,
                    &operator_source,
                )
                .await?;
            let run_id = snapshot.id.clone();
            return Ok(FileTurnOutcome {
                run: serde_json::to_value(snapshot).unwrap_or(json!({ "id": run_id })),
                steered: true,
            });
        }
        FileTurn::Start {
            folder,
            space_id,
            request_id,
        } => (folder, space_id, request_id),
    };
    let pool = runtime.pool();
    let pool = pool.as_ref();
    rushdino_agent::mission_folders::pin(pool, mission_id, &folder).await?;
    // Before the turn starts, so its first recall already includes the Space's memory.
    rushdino_agent::memory_scope::set_project(pool, mission_id, Some(&space_id)).await?;
    let run = start_http_run_in_with_source(
        runtime,
        operator_id,
        request_id,
        StartRunInput {
            message: prompt,
            conversation_id: Some(conversation_id.to_owned()),
            session_id: None,
            profile_id: None,
            model: None,
            thinking_mode: None,
            skill_names: Vec::new(),
        },
        Some(mission_id.to_owned()),
        Some(operator_source),
    )
    .await?;
    let id = run.id.clone();
    Ok(FileTurnOutcome {
        run: serde_json::to_value(run).unwrap_or(json!({ "id": id })),
        steered: false,
    })
}

/// Retires `mission_id` and stops any background processes started inside it.
pub(crate) async fn retire_mission(
    pool: &sqlx::SqlitePool,
    background_processes: &rushdino_agent::background_processes::BackgroundProcesses,
    mission_id: &str,
) -> Result<()> {
    rushdino_agent::mission_folders::retire_and_stop(pool, background_processes, mission_id)
        .await?;
    Ok(())
}
