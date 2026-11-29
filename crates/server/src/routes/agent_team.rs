//! Operator team HQ routes: persist teammates and assign work.

use axum::{extract::Path, extract::State, Json};
use serde::{Deserialize, Serialize};

use rushdino_agent::{AssignWorkInput, AssignmentRecord, PersistTeammateInput};
use rushdino_common::{AppError, Result};

use crate::agent_workspace_service::{
    agent_to_list_item, agent_workspace, offline_agent_manager, AgentListItem,
};
use crate::state::AppState;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistTeammateRequest {
    pub name: String,
    pub display_name: Option<String>,
    pub description: Option<String>,
    #[serde(default)]
    pub system_prompt: String,
    pub rules: Option<String>,
    pub icon: Option<String>,
    pub tools: Option<String>,
    pub skills: Option<String>,
    pub color: Option<String>,
    pub avatar: Option<rushdino_agent::BotAvatarSpec>,
    pub inbox_enabled: Option<bool>,
    #[serde(default)]
    pub data_capable: bool,
    pub claim_tags: Option<String>,
    pub temperament: Option<String>,
    pub profile_id: Option<String>,
    pub model: Option<String>,
    /// fast, balanced or deep; omitted keeps the agent's current tier.
    pub model_tier: Option<String>,
    /// Optional reasoning effort (`off`, `minimal`, `low`, `medium`, `high`, `xhigh`, `max`, `adaptive`).
    pub effort: Option<String>,
    /// What this teammate owns (deliverables and definition of done).
    pub owns: Option<String>,
    /// Actions prohibited without explicit approval.
    pub anti_jobs: Option<String>,
    /// Behavioral autonomy tier (`hand_over`, `review`, `approve`).
    pub oversight: Option<String>,
    /// Required proof of work before reporting completion.
    pub proof_requirements: Option<String>,
    /// Optional Space id this bot belongs to. Empty string clears it.
    pub space_id: Option<String>,
    /// Optional Space Lead flag when `space_id` is set.
    pub space_lead: Option<bool>,
    /// True when creating: an existing agent with the same id is a conflict.
    #[serde(default)]
    pub create: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssignWorkRequest {
    pub message: String,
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

/// POST /api/agents — create or update a named peer bot in SQLite (`bots`).
/// With `create: true`, an existing id returns 409 instead of overwriting.
pub async fn persist_agent(
    State(state): State<AppState>,
    Json(payload): Json<PersistTeammateRequest>,
) -> Result<Json<AgentListItem>> {
    let engine = state.engine_opt();
    let config = state.config();
    let input = PersistTeammateInput {
        name: payload.name,
        display_name: payload.display_name,
        description: payload.description,
        system_prompt: payload.system_prompt,
        rules: payload.rules,
        icon: payload.icon,
        tools: payload.tools,
        skills: payload.skills,
        color: payload.color,
        avatar: payload.avatar,
        inbox_enabled: payload.inbox_enabled,
        data_capable: payload.data_capable,
        claim_tags: payload.claim_tags,
        temperament: payload.temperament,
        profile_id: payload.profile_id,
        model: payload.model,
        model_tier: payload.model_tier,
        effort: payload.effort,
        owns: payload.owns,
        anti_jobs: payload.anti_jobs,
        oversight: payload.oversight,
        proof_requirements: payload.proof_requirements,
        space_id: payload.space_id,
        space_lead: payload.space_lead,
        create: payload.create,
    };
    let template = match engine.as_ref() {
        Some(engine) => engine.persist_teammate(input).await?,
        None => {
            let offline = offline_agent_manager(&state).await?;
            rushdino_agent::persist_teammate_async(&offline, input).await?
        }
    };
    let workspace = agent_workspace(&config.data_dir.join("agents"), &template.name);
    let pending_inputs = state.input_gate.list_pending().await;
    let status = match engine.as_ref() {
        Some(engine) => engine
            .derive_agent_statuses(std::slice::from_ref(&template.name), &pending_inputs)
            .await?
            .remove(&template.name)
            .unwrap_or_default(),
        None => rushdino_agent::derive_agent_statuses(
            state.pool().as_ref(),
            state.runtime.safety().auto_pause.as_ref(),
            &pending_inputs,
            std::slice::from_ref(&template.name),
        )
        .await?
        .remove(&template.name)
        .unwrap_or_default(),
    };
    let (resolved_model, model_source) = match (&template.profile_id, &template.model) {
        (Some(pid), Some(m)) if !pid.trim().is_empty() && !m.trim().is_empty() => {
            (Some(m.clone()), Some("pinned"))
        }
        _ => match engine.as_ref() {
            Some(engine) => {
                let choice = engine.resolve_agent_model(&template);
                (Some(choice.model), Some(choice.source))
            }
            None => (
                template.model.clone(),
                template.model.as_ref().map(|_| "pinned"),
            ),
        },
    };
    let mut item = agent_to_list_item(template, workspace);
    item.mood = status.mood;
    item.active_task = status.active_task;
    item.activity = status.activity;
    item.pending_inbox_count = status.pending_inbox_count;
    item.pending_approval_count = status.pending_approval_count;
    item.last_completed_at = status.last_completed_at;
    item.last_outcome = status.last_outcome;
    item.last_outcome_at = status.last_outcome_at;
    item.health = status.health;
    item.resolved_model = resolved_model;
    item.model_source = model_source;
    Ok(Json(item))
}

/// POST /api/agents/:id/assign — persist work targeted at a named teammate.
pub async fn assign_agent_work(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<AssignWorkRequest>,
) -> Result<Json<AssignmentResponse>> {
    let engine = state.engine()?;
    if id.trim().is_empty() {
        return Err(AppError::Validation("invalid agent id".to_owned()));
    }
    let record = engine
        .assign_work_to_agent(AssignWorkInput {
            agent_id: id,
            message: payload.message,
        })
        .await?;
    Ok(Json(AssignmentResponse::from(record)))
}
