use axum::{
    extract::{Path, State},
    Json,
};
use serde::Deserialize;

use rushdino_agent::{AssignmentRecord, PersistTeammateInput};
use rushdino_common::{
    bot_service_identity::{self, BotAccountServices},
    Result,
};

use crate::{
    agent_workspace_service::{self, AgentListItem, AgentRuntimeResponse},
    routes::common::DeleteAck,
    state::AppState,
};

pub async fn list_agents(State(state): State<AppState>) -> Result<Json<serde_json::Value>> {
    let items = agent_workspace_service::list_agents(&state).await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

pub async fn list_service_identities(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<BotAccountServices>> {
    let id = rushdino_common::bot_identity::resolve(&state.pool(), &id).await?;
    Ok(Json(
        bot_service_identity::list_for_bot(state.pool().as_ref(), &id).await?,
    ))
}

/// GET /api/agents/main — return the primary `main` (`Dino`) bot from SQLite `bots`.
pub async fn get_main_agent(State(state): State<AppState>) -> Result<Json<AgentListItem>> {
    Ok(Json(agent_workspace_service::get_main_agent(&state).await?))
}

/// GET /api/agents/:id — return one bot by id or 404 if not found.
pub async fn get_agent(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<AgentListItem>> {
    Ok(Json(agent_workspace_service::get_agent(&state, &id).await?))
}

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateAgentRequest {
    pub display_name: Option<String>,
    pub description: Option<String>,
    pub system_prompt: Option<String>,
    pub rules: Option<String>,
    pub icon: Option<String>,
    pub skills: Option<String>,
    pub color: Option<String>,
    pub avatar: Option<rushdino_agent::BotAvatarSpec>,
    pub inbox_enabled: Option<bool>,
    pub data_capable: Option<bool>,
    pub claim_tags: Option<String>,
    pub temperament: Option<String>,
    pub profile_id: Option<String>,
    pub model: Option<String>,
    pub model_tier: Option<String>,
    pub effort: Option<String>,
}

/// PATCH /api/agents/:id — update an existing bot; returns 404 if not found (never creates).
pub async fn update_agent(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<UpdateAgentRequest>,
) -> Result<Json<AgentListItem>> {
    let input = PersistTeammateInput {
        name: id.clone(),
        display_name: payload.display_name,
        description: payload.description,
        system_prompt: payload.system_prompt,
        rules: payload.rules,
        icon: payload.icon,
        skills: payload.skills,
        color: payload.color,
        avatar: payload.avatar,
        inbox_enabled: payload.inbox_enabled,
        data_capable: payload.data_capable.unwrap_or(false),
        claim_tags: payload.claim_tags,
        temperament: payload.temperament,
        profile_id: payload.profile_id,
        model: payload.model,
        model_tier: payload.model_tier,
        effort: payload.effort,
        create: false,
        greet: None,
    };
    Ok(Json(
        agent_workspace_service::update_agent(&state, &id, input).await?,
    ))
}

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetAgentTeamRequest {
    /// The bot this one reports to; `main` (or empty) puts it directly under Main.
    pub reports_to: Option<String>,
    /// Pause (true) or resume (false) the bot pulling its next board task by itself.
    pub autopull_paused: Option<bool>,
}

/// PUT /api/agents/:id/team — the operator sets a bot's place in the hierarchy.
pub async fn set_agent_team(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<SetAgentTeamRequest>,
) -> Result<Json<AgentListItem>> {
    let id = rushdino_common::bot_identity::resolve(&state.pool(), &id).await?;
    let hierarchy = rushdino_agent::team_hierarchy::HierarchyStore::new(state.pool());
    if let Some(manager) = payload.reports_to.as_deref() {
        hierarchy.set_reports_to(&id, Some(manager)).await?;
    }
    if let Some(paused) = payload.autopull_paused {
        hierarchy.set_autopull_paused(&id, paused).await?;
    }
    Ok(Json(agent_workspace_service::get_agent(&state, &id).await?))
}

/// Clears an auto-pause and the Agent's consecutive-failure count.
pub async fn resume_agent(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<AgentListItem>> {
    Ok(Json(
        agent_workspace_service::resume_agent(&state, &id).await?,
    ))
}

pub async fn get_agent_runtime(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<AgentRuntimeResponse>> {
    Ok(Json(
        agent_workspace_service::get_agent_runtime(&state, &id).await?,
    ))
}

pub async fn delete_main_agent(State(state): State<AppState>) -> Result<Json<DeleteAck>> {
    let id = rushdino_agent::agent_manager::MAIN_BOT_SLUG;
    agent_workspace_service::delete_agent(&state, id).await?;
    Ok(Json(DeleteAck::new(id)))
}

pub async fn delete_agent(
    Path(agent_id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<DeleteAck>> {
    agent_workspace_service::delete_agent(&state, &agent_id).await?;
    Ok(Json(DeleteAck::new(agent_id)))
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AssignWorkRequest {
    pub message: String,
    pub request_id: Option<String>,
}

/// POST /api/agents — create or update a named peer bot in SQLite (`bots`).
/// With `create: true`, an existing id returns 409 instead of overwriting.
pub async fn persist_agent(
    State(state): State<AppState>,
    Json(input): Json<PersistTeammateInput>,
) -> Result<Json<AgentListItem>> {
    Ok(Json(
        agent_workspace_service::persist_agent(&state, input).await?,
    ))
}

/// POST /api/agents/:id/assign — persist work targeted at a named teammate.
pub async fn assign_agent_work(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<AssignWorkRequest>,
) -> Result<Json<AssignmentRecord>> {
    Ok(Json(
        agent_workspace_service::assign_agent_work(&state, id, payload.message, payload.request_id)
            .await?,
    ))
}

/// `POST /api/images`: generates one image as the calling agent, or for the operator.
pub async fn generate_image(
    State(state): State<AppState>,
    Json(request): Json<rushdino_agent::images::ImageRequest>,
) -> Result<Json<rushdino_agent::images::GeneratedImage>> {
    Ok(Json(state.engine()?.generate_image(request, None).await?))
}
