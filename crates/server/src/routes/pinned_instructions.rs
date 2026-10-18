//! The user's pinned instructions: list, create, edit and remove (ADR 0035). Only the signed
//! operator reaches these routes; no agent tool or dream writes pins.
use std::collections::{BTreeSet, HashSet};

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
    /// a Project pin. A Project's own pins come first there, so a global pin delivered in Main
    /// can still be left out of that Project's briefs.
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
    let scopes: BTreeSet<Option<String>> = pins.iter().map(|pin| pin.project_id.clone()).collect();
    let mut delivered = HashSet::new();
    for project in scopes {
        for pin in store.delivered(project.as_deref()).await? {
            if pin.project_id == project {
                delivered.insert(pin.id);
            }
        }
    }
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
    Ok(Json(
        store(&state)
            .create(NewPin {
                project_id: request.project_id,
                text: request.text,
                attribute,
                instructed_at: Some(sent_at),
                ..NewPin::default()
            })
            .await?,
    ))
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
    Ok(Json(
        store(&state)
            .edit(&id, request.text.as_deref(), request.attribute.as_deref())
            .await?,
    ))
}

pub async fn remove(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path(id): Path<String>,
) -> std::result::Result<StatusCode, PilotApiError> {
    state.orchestration.owner(principal)?;
    store(&state).remove(&id).await?;
    Ok(StatusCode::NO_CONTENT)
}
