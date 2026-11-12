//! The user's pinned instructions: list, create, edit and remove (ADR 0035). Only the signed
//! operator reaches these routes; no agent tool or dream writes pins.
use std::collections::{BTreeSet, HashMap, HashSet};

use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    Extension, Json,
};
use rushdino_agent::pinned_instructions::{NewPin, PinnedInstruction, PinnedInstructions, Scope};
use rushdino_common::AppError;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{
    orchestration::{AuthenticatedOperator, PilotApiError},
    state::AppState,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListQuery {
    project_id: Option<String>,
    /// `global` lists only global pins.
    scope: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateRequest {
    text: String,
    project_id: Option<String>,
    attribute: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EditRequest {
    text: Option<String>,
    attribute: Option<String>,
}

/// A pin as the client shows it: whether the budget lets it reach its context.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PinView {
    #[serde(flatten)]
    pin: PinnedInstruction,
    /// Whether it fits the budget of its own scope: Main's for a global pin, its Project's for
    /// a Project pin.
    delivered: bool,
    /// For a global pin, the Projects, by id, whose briefs leave it out: their own pins use
    /// their budget first. Only Projects with pins of their own can; empty for a Project pin.
    crowded_out_in: Vec<String>,
}

fn store(state: &AppState) -> PinnedInstructions {
    PinnedInstructions::new(
        state.pool(),
        state.config().prompt.pinned_instructions_max_chars,
    )
}

pub async fn list(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Query(query): Query<ListQuery>,
) -> std::result::Result<Json<Value>, PilotApiError> {
    state.orchestration.owner(principal)?;
    let store = store(&state);
    let scope = match (&query.project_id, query.scope.as_deref()) {
        (Some(project), _) => Scope::Project(project),
        (None, Some("global")) => Scope::Global,
        (None, None | Some("all")) => Scope::All,
        (None, Some(other)) => {
            return Err(AppError::Validation(format!("unknown scope {other}")).into())
        }
    };
    let pins = store.active(scope).await?;
    let projects: BTreeSet<String> = store
        .active(Scope::All)
        .await?
        .into_iter()
        .filter_map(|pin| pin.project_id)
        .collect();
    let mut delivered: HashSet<String> = store
        .delivered(None)
        .await?
        .into_iter()
        .map(|pin| pin.id)
        .collect();
    let mut crowded: HashMap<String, Vec<String>> = HashMap::new();
    for project in projects {
        let there = store.delivered(Some(&project)).await?;
        let reached: HashSet<&str> = there.iter().map(|pin| pin.id.as_str()).collect();
        for pin in pins.iter().filter(|pin| pin.project_id.is_none()) {
            if !reached.contains(pin.id.as_str()) {
                crowded
                    .entry(pin.id.clone())
                    .or_default()
                    .push(project.clone());
            }
        }
        delivered.extend(
            there
                .into_iter()
                .filter(|pin| pin.project_id.as_deref() == Some(project.as_str()))
                .map(|pin| pin.id),
        );
    }
    let pins: Vec<PinView> = pins
        .into_iter()
        .map(|pin| PinView {
            delivered: delivered.contains(&pin.id),
            crowded_out_in: crowded.remove(&pin.id).unwrap_or_default(),
            pin,
        })
        .collect();
    Ok(Json(
        json!({"pins": pins, "budgetChars": store.budget_chars()}),
    ))
}

pub async fn create(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Json(request): Json<CreateRequest>,
) -> std::result::Result<Json<PinnedInstruction>, PilotApiError> {
    let sent_at = chrono::Utc::now();
    state.orchestration.owner(principal)?;
    if let Some(project) = &request.project_id {
        let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM projects WHERE id=?)")
            .bind(project)
            .fetch_one(state.pool().as_ref())
            .await
            .map_err(AppError::from)?;
        if !exists {
            return Err(AppError::NotFound("project not found".into()).into());
        }
    }
    let attribute = match request.attribute.filter(|name| !name.trim().is_empty()) {
        Some(attribute) => attribute,
        None => match state.engine_opt() {
            Some(engine) => {
                engine
                    .pin_attribute(request.project_id.as_deref(), &request.text)
                    .await
            }
            None => String::new(),
        },
    };
    let pin = store(&state)
        .create(NewPin {
            project_id: request.project_id,
            text: request.text,
            attribute,
            instructed_at: Some(sent_at),
            ..NewPin::default()
        })
        .await?;
    if let Some(engine) = state.engine_opt() {
        engine.invalidate_pending_epoch_cache();
    }
    Ok(Json(pin))
}

pub async fn edit(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path(id): Path<String>,
    Json(request): Json<EditRequest>,
) -> std::result::Result<Json<PinnedInstruction>, PilotApiError> {
    state.orchestration.owner(principal)?;
    if request.text.is_none() && request.attribute.is_none() {
        return Err(AppError::Validation("Send text or an attribute to change.".into()).into());
    }
    let pin = store(&state)
        .edit(&id, request.text.as_deref(), request.attribute.as_deref())
        .await?;
    if let Some(engine) = state.engine_opt() {
        engine.invalidate_pending_epoch_cache();
    }
    Ok(Json(pin))
}

pub async fn remove(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path(id): Path<String>,
) -> std::result::Result<StatusCode, PilotApiError> {
    state.orchestration.owner(principal)?;
    store(&state).remove(&id).await?;
    if let Some(engine) = state.engine_opt() {
        engine.invalidate_pending_epoch_cache();
    }
    Ok(StatusCode::NO_CONTENT)
}
