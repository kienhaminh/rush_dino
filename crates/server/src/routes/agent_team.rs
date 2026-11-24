//! Operator team HQ routes: persist teammates, assign work, and hand off tasks.

use axum::{extract::Path, extract::State, Json};
use serde::{Deserialize, Serialize};

use rushdino_agent::{AssignWorkInput, AssignmentRecord, HandoffInput, PersistTeammateInput};
use rushdino_common::{AppError, Result};

use crate::routes::agent_view::{agent_to_list_item, agent_workspace, AgentListItem};
use crate::state::AppState;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistTeammateRequest {
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub system_prompt: String,
    pub icon: Option<String>,
    pub tools: Option<String>,
    pub skills: Option<String>,
    pub inbox_enabled: Option<bool>,
    #[serde(default)]
    pub data_capable: bool,
    pub claim_tags: Option<String>,
    pub temperament: Option<String>,
    /// fast, balanced or deep; omitted keeps the agent's current tier.
    pub model_tier: Option<String>,
    /// What this teammate owns (deliverables and definition of done).
    pub owns: Option<String>,
    /// Actions prohibited without explicit approval.
    pub anti_jobs: Option<String>,
    /// Behavioral autonomy tier (`hand_over`, `review`, `approve`).
    pub oversight: Option<String>,
    /// Required proof of work before reporting completion.
    pub proof_requirements: Option<String>,
    /// True when creating: an existing agent with the same id is a conflict.
    #[serde(default)]
    pub create: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssignWorkRequest {
    pub message: String,
    pub model_tier: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoffRequest {
    pub to: String,
    pub message: String,
    pub from: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssignmentResponse {
    pub assignment_id: String,
    pub agent_id: String,
    pub agent_name: String,
    pub conversation_id: String,
    pub from: String,
    pub to: String,
    pub message: String,
}

impl From<AssignmentRecord> for AssignmentResponse {
    fn from(record: AssignmentRecord) -> Self {
        Self {
            assignment_id: record.assignment_id,
            agent_id: record.agent_id,
            agent_name: record.agent_name,
            conversation_id: record.conversation_id,
            from: record.from,
            to: record.to,
            message: record.message,
        }
    }
}

/// POST /api/agents — create or update a named teammate on this machine.
/// With `create: true`, an existing id returns 409 instead of overwriting.
pub async fn persist_agent(
    State(state): State<AppState>,
    Json(payload): Json<PersistTeammateRequest>,
) -> Result<Json<AgentListItem>> {
    let engine = state.engine()?;
    let config = state.config();
    let template = engine
        .persist_teammate(PersistTeammateInput {
            name: payload.name,
            description: payload.description,
            system_prompt: payload.system_prompt,
            icon: payload.icon,
            tools: payload.tools,
            skills: payload.skills,
            inbox_enabled: payload.inbox_enabled,
            data_capable: payload.data_capable,
            claim_tags: payload.claim_tags,
            temperament: payload.temperament,
            model_tier: payload.model_tier,
            owns: payload.owns,
            anti_jobs: payload.anti_jobs,
            oversight: payload.oversight,
            proof_requirements: payload.proof_requirements,
            create: payload.create,
        })
        .await?;
    let workspace = agent_workspace(&config.data_dir.join("agents"), &template.name);
    let choice = engine.resolve_agent_model(&template);
    let pending_inputs = state.input_gate.list_pending().await;
    let status = engine
        .derive_agent_statuses(std::slice::from_ref(&template.name), &pending_inputs)
        .await?
        .remove(&template.name)
        .unwrap_or_default();
    let mut item = agent_to_list_item(template, workspace);
    item.mood = status.mood;
    item.active_task = status.active_task;
    item.pending_inbox_count = status.pending_inbox_count;
    item.health = status.health;
    item.resolved_model = Some(choice.model);
    item.model_source = Some(choice.source);
    Ok(Json(item))
}

/// POST /api/agents/:id/assign — persist work targeted at a named teammate.
pub async fn assign_agent_work(
    Path(id): Path<String>,
    State(state): State<AppState>,
    caller: crate::routes::RequestCaller,
    Json(payload): Json<AssignWorkRequest>,
) -> Result<Json<AssignmentResponse>> {
    let engine = state.engine()?;
    if id.trim().is_empty() {
        return Err(AppError::Validation("invalid agent id".to_owned()));
    }
    let work = engine.assign_work_to_agent(AssignWorkInput {
        agent_id: id,
        message: payload.message,
        model_tier: payload.model_tier,
    });
    let record = match caller.caller() {
        Some(caller) => {
            rushdino_agent::tools::bash::with_tool_execution_context(caller.context(), work).await?
        }
        None => work.await?,
    };
    Ok(Json(AssignmentResponse::from(record)))
}

/// POST /api/agents/:id/handoff — persist a sender→receiver handoff.
pub async fn handoff_agent_work(
    Path(id): Path<String>,
    State(state): State<AppState>,
    caller: crate::routes::RequestCaller,
    Json(payload): Json<HandoffRequest>,
) -> Result<Json<rushdino_agent::AgentMessage>> {
    let engine = state.engine()?;
    let from = payload
        .from
        .filter(|value| !value.trim().is_empty())
        .unwrap_or(id);
    let work = engine.handoff_between_agents(HandoffInput {
        from,
        to: payload.to,
        message: payload.message,
    });
    let record = match caller.caller() {
        Some(caller) => {
            rushdino_agent::tools::bash::with_tool_execution_context(caller.context(), work).await?
        }
        None => work.await?,
    };
    Ok(Json(record))
}
