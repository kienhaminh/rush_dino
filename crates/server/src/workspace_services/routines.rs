//! Routine CRUD and run-history service helpers.

use rushdino_agent::{
    AgentLoop, AgentLoopRun, AgentLoopStore, CreateAgentLoopInput, UpdateAgentLoopInput,
};
use rushdino_common::{AppError, Result};

use super::{bots::optional_bot_filter, offline_agent_manager, skills::validate_playbook_skill};
use crate::state::AppState;

pub(crate) async fn list_loops(state: &AppState, agent_id: Option<&str>) -> Result<Vec<AgentLoop>> {
    let filter = optional_bot_filter(state, agent_id).await?;
    let agent_id = filter.as_deref();
    match state.engine_opt() {
        Some(engine) => engine.list_agent_loops(agent_id).await,
        None => AgentLoopStore::new(state.pool()).list(agent_id).await,
    }
}

pub(crate) async fn get_loop(state: &AppState, id: &str) -> Result<AgentLoop> {
    AgentLoopStore::new(state.pool())
        .get(id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("unknown agent loop: {id}")))
}

pub(crate) async fn create_loop(
    state: &AppState,
    input: CreateAgentLoopInput,
) -> Result<AgentLoop> {
    validate_playbook_skill(state, input.skill_name.as_deref())?;
    match state.engine_opt() {
        Some(engine) => engine.create_agent_loop(input).await,
        None => {
            let manager = offline_agent_manager(&state.runtime).await?;
            AgentLoopStore::new(state.pool())
                .with_safety(state.runtime.safety().clone())
                .create(&manager, input, chrono::Utc::now())
                .await
        }
    }
}

pub(crate) async fn update_loop(
    state: &AppState,
    id: &str,
    input: UpdateAgentLoopInput,
) -> Result<AgentLoop> {
    if let Some(Some(name)) = &input.skill_name {
        validate_playbook_skill(state, Some(name))?;
    }
    match state.engine_opt() {
        Some(engine) => engine.update_agent_loop(id, input).await,
        None => {
            AgentLoopStore::new(state.pool())
                .with_safety(state.runtime.safety().clone())
                .update(id, input, chrono::Utc::now())
                .await
        }
    }
}

pub(crate) async fn delete_loop(state: &AppState, id: &str) -> Result<()> {
    match state.engine_opt() {
        Some(engine) => engine.delete_agent_loop(id).await,
        None => AgentLoopStore::new(state.pool()).delete(id).await,
    }
}

pub(crate) async fn list_loop_runs(
    state: &AppState,
    id: &str,
    limit: i64,
) -> Result<Vec<AgentLoopRun>> {
    match state.engine_opt() {
        Some(engine) => engine.list_agent_loop_runs(id, limit).await,
        None => AgentLoopStore::new(state.pool()).list_runs(id, limit).await,
    }
}
