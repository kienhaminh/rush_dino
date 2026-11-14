//! The user's pinned instructions: list, create, edit and remove (ADR 0035). Only the signed
//! operator reaches these routes; no agent tool or dream writes pins.
use std::collections::HashSet;

use axum::{
    extract::{Path, State},
    http::StatusCode,
    Extension, Json,
};
use rushdino_agent::pinned_instructions::{NewPin, PinnedInstruction, PinnedInstructions};
use rushdino_common::AppError;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{
    operator::{AuthenticatedOperator, PilotApiError},
    state::AppState,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateRequest {
    text: String,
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
    /// Whether it fits the delivery budget.
    delivered: bool,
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
) -> std::result::Result<Json<Value>, PilotApiError> {
    state.operator.owner(principal)?;
    let store = store(&state);
    let pins = store.active().await?;
    let delivered: HashSet<String> = store
        .delivered()
        .await?
        .into_iter()
        .map(|pin| pin.id)
        .collect();
    let pins: Vec<PinView> = pins
        .into_iter()
        .map(|pin| PinView {
            delivered: delivered.contains(&pin.id),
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
    state.operator.owner(principal)?;
    let attribute = match request.attribute.filter(|name| !name.trim().is_empty()) {
        Some(attribute) => attribute,
        None => match state.engine_opt() {
            Some(engine) => engine.pin_attribute(&request.text).await,
            None => String::new(),
        },
    };
    let pin = store(&state)
        .create(NewPin {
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
    state.operator.owner(principal)?;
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
    state.operator.owner(principal)?;
    store(&state).remove(&id).await?;
    if let Some(engine) = state.engine_opt() {
        engine.invalidate_pending_epoch_cache();
    }
    Ok(StatusCode::NO_CONTENT)
}
