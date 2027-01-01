//! Bot CRUD, direct bot messaging, and team activity endpoints.
//!
//! All bots share one uniform execution path; `main` differs solely in being the default
//! seeded bot that cannot be deleted.
use axum::{
    Json,
    extract::{Path, State},
};
use rushdino_agent::team::BotPermission;
use rushdino_common::{Result, models::DESKTOP_CONVERSATION_ID};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    runtime::{start_greeting, start_turn},
    state::AppState,
    store::{BotRecord, BotUpdate, MAIN_BOT_ID},
};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CreateBotRequest {
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default, alias = "systemPrompt")]
    pub instructions: String,
    #[serde(default)]
    pub profile_id: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub permissions: Option<Vec<BotPermission>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UpdateBotRequest {
    #[serde(alias = "name")]
    pub display_name: Option<String>,
    #[serde(alias = "instructions")]
    pub system_prompt: Option<String>,
    #[serde(default)]
    pub profile_id: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub permissions: Option<Vec<BotPermission>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DirectMessageRequest {
    pub message: String,
}

pub(crate) async fn list(State(state): State<AppState>) -> Result<Json<Value>> {
    let bots = state.bots.list().await?;
    let items: Vec<Value> = bots.iter().map(|bot| bot_json(&state, bot)).collect();
    Ok(Json(json!({ "items": items })))
}

pub(crate) async fn create(
    State(state): State<AppState>,
    Json(payload): Json<CreateBotRequest>,
) -> Result<Json<Value>> {
    let (id, display) = match payload
        .id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(id) => (id, payload.display_name.as_deref().unwrap_or(&payload.name)),
        None => (
            payload.name.as_str(),
            payload.display_name.as_deref().unwrap_or(&payload.name),
        ),
    };
    let perms = payload.permissions.as_deref().unwrap_or(&[]);
    let mut created = state
        .bots
        .create(id, display, &payload.instructions, perms)
        .await?;
    if payload.profile_id.is_some() || payload.model.is_some() || payload.effort.is_some() {
        created = state
            .bots
            .update(
                &created.id,
                BotUpdate {
                    profile_id: payload.profile_id.as_deref().map(Some),
                    model: payload.model.as_deref().map(Some),
                    effort: payload.effort.as_deref().map(Some),
                    ..BotUpdate::default()
                },
            )
            .await?;
    }
    let conv_id = bot_conversation_id(&created.id);
    state
        .store
        .ensure_bot_session(&conv_id, &created.id, &created.name)
        .await?;
    start_greeting(state.clone(), created.clone(), conv_id);
    state.task_dispatcher.bump_roster();
    Ok(Json(bot_json(&state, &created)))
}

pub(crate) async fn get(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    let bot = state.bots.get(&id).await?;
    Ok(Json(bot_json(&state, &bot)))
}

pub(crate) async fn update(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<UpdateBotRequest>,
) -> Result<Json<Value>> {
    let updated = state
        .bots
        .update(
            &id,
            BotUpdate {
                name: payload.display_name.as_deref(),
                instructions: payload.system_prompt.as_deref(),
                profile_id: payload.profile_id.as_deref().map(Some),
                model: payload.model.as_deref().map(Some),
                effort: payload.effort.as_deref().map(Some),
                permissions: payload.permissions.as_deref(),
            },
        )
        .await?;
    state.task_dispatcher.bump_roster();
    Ok(Json(bot_json(&state, &updated)))
}

pub(crate) async fn delete(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    state.bots.delete(&id).await?;
    state.task_dispatcher.bump_roster();
    Ok(Json(json!({ "id": id, "deleted": true })))
}

pub(crate) async fn message(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<DirectMessageRequest>,
) -> Result<Json<Value>> {
    let bot = state.bots.get(&id).await?;
    let conversation_id = bot_conversation_id(&bot.id);
    state
        .store
        .ensure_bot_session(&conversation_id, &bot.id, &bot.name)
        .await?;
    let snapshot = start_turn(
        state,
        bot.id.clone(),
        conversation_id.clone(),
        payload.message,
    )
    .await?;
    Ok(Json(json!({
        "runId": snapshot.id,
        "botId": bot.id,
        "conversationId": conversation_id,
        "state": snapshot.state,
    })))
}

fn bot_conversation_id(bot_id: &str) -> String {
    if bot_id == MAIN_BOT_ID {
        DESKTOP_CONVERSATION_ID.to_owned()
    } else {
        format!("bot:{bot_id}")
    }
}

fn bot_json(state: &AppState, bot: &BotRecord) -> Value {
    let active = state.bus.active_run_for_bot(&bot.id);
    let mood = if active.is_some() { "focused" } else { "idle" };
    let current_step = active
        .as_ref()
        .and_then(|run| run.plan.first())
        .map(|step| step.title.clone());
    let status = state.providers.status();
    let profile_id = bot.profile_id.clone().or(status.profile_id);
    let resolved_model = bot.model.clone().or(status.model_name);
    let model_source = if bot.profile_id.is_some() || bot.model.is_some() {
        "bot"
    } else {
        "config"
    };

    json!({
        "id": bot.id,
        "slug": bot.id,
        "isMain": bot.is_default(),
        "name": bot.name,
        "emoji": "🦕",
        "workspace": state.work_dir.display().to_string(),
        "description": "",
        "systemPrompt": bot.instructions,
        "permissions": bot.permissions,
        "inboxEnabled": true,
        "dataCapable": false,
        "profileId": profile_id,
        "model": bot.model,
        "resolvedModel": resolved_model,
        "effort": bot.effort,
        "modelSource": model_source,
        "mood": mood,
        "currentStep": current_step,
        "pendingInboxCount": 0,
        "pendingApprovalCount": 0,
    })
}
