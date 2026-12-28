use axum::{
    extract::{Path, State},
    Json,
};
use serde::Deserialize;

use rushdino_agent::{DirectMessageReceipt, PersistTeammateInput};
use rushdino_common::{
    bot_service_identity::{self, BotAccountServices},
    Result,
};

use crate::{
    routes::common::DeleteAck,
    state::AppState,
    workspace_services::{self, AgentListItem, AgentRuntimeResponse},
};

pub async fn list_agents(State(state): State<AppState>) -> Result<Json<serde_json::Value>> {
    let items = workspace_services::list_agents(&state).await?;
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

/// GET /api/bots/main — return the primary `main` (`Dino`) bot from SQLite `bots`.
pub async fn get_main_agent(State(state): State<AppState>) -> Result<Json<AgentListItem>> {
    Ok(Json(workspace_services::get_main_agent(&state).await?))
}

/// GET /api/bots/:id — return one bot by id or 404 if not found.
pub async fn get_agent(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<AgentListItem>> {
    Ok(Json(workspace_services::get_agent(&state, &id).await?))
}

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateAgentRequest {
    pub expected_revision: Option<String>,
    #[schemars(length(max = 40), regex(pattern = rushdino_common::bot_identity::NAME_OR_TITLE_PATTERN))]
    pub display_name: Option<String>,
    #[serde(alias = "position")]
    #[schemars(length(max = 40), regex(pattern = rushdino_common::bot_identity::NAME_OR_TITLE_PATTERN))]
    pub team_role: Option<String>,
    pub description: Option<String>,
    /// Editable Markdown body without the generated introduction or tone.
    pub system_prompt: Option<String>,
    pub icon: Option<String>,
    pub skills: Option<String>,
    pub color: Option<String>,
    pub avatar: Option<rushdino_agent::BotAvatarSpec>,
    pub inbox_enabled: Option<bool>,
    pub data_capable: Option<bool>,
    pub temperament: Option<String>,
    pub profile_id: Option<String>,
    pub model: Option<String>,
    pub model_tier: Option<String>,
    pub effort: Option<String>,
}

/// PATCH /api/bots/:id — update an existing bot; returns 404 if not found (never creates).
pub async fn update_agent(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<UpdateAgentRequest>,
) -> Result<Json<AgentListItem>> {
    let input = PersistTeammateInput {
        name: id.clone(),
        expected_revision: payload.expected_revision,
        display_name: payload.display_name,
        team_role: payload.team_role,
        description: payload.description,
        system_prompt: payload.system_prompt,
        icon: payload.icon,
        skills: payload.skills,
        color: payload.color,
        avatar: payload.avatar,
        inbox_enabled: payload.inbox_enabled,
        data_capable: payload.data_capable.unwrap_or(false),
        temperament: payload.temperament,
        profile_id: payload.profile_id,
        model: payload.model,
        model_tier: payload.model_tier,
        effort: payload.effort,
        create: false,
        greet: None,
    };
    Ok(Json(
        workspace_services::update_agent(&state, &id, input).await?,
    ))
}

/// Clears an auto-pause and the Agent's consecutive-failure count.
pub async fn resume_agent(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<AgentListItem>> {
    Ok(Json(workspace_services::resume_agent(&state, &id).await?))
}

pub async fn get_agent_runtime(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<AgentRuntimeResponse>> {
    Ok(Json(
        workspace_services::get_agent_runtime(&state, &id).await?,
    ))
}

pub async fn delete_main_agent(State(state): State<AppState>) -> Result<Json<DeleteAck>> {
    let id = rushdino_agent::agent_manager::MAIN_BOT_SLUG;
    workspace_services::delete_agent(&state, id).await?;
    Ok(Json(DeleteAck::new(id)))
}

pub async fn delete_agent(
    Path(agent_id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<DeleteAck>> {
    workspace_services::delete_agent(&state, &agent_id).await?;
    Ok(Json(DeleteAck::new(agent_id)))
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DirectMessageRequest {
    #[serde(alias = "question_id")]
    pub question_id: Option<String>,
    pub message: String,
    pub request_id: Option<String>,
}

/// POST /api/bots — create or update a named peer bot in SQLite (`bots`).
/// With `create: true`, an existing id returns 409 instead of overwriting.
pub async fn persist_agent(
    State(state): State<AppState>,
    Json(input): Json<PersistTeammateInput>,
) -> Result<Json<AgentListItem>> {
    Ok(Json(
        workspace_services::persist_agent(&state, input).await?,
    ))
}

/// POST /api/bots/:id/messages — send a direct message to a teammate.
pub async fn send_direct_message(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<DirectMessageRequest>,
) -> Result<Json<DirectMessageReceipt>> {
    Ok(Json(
        workspace_services::send_direct_message(
            &state,
            id,
            payload.message,
            payload.request_id,
            payload.question_id,
        )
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
