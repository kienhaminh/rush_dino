//! Dreams (ADR 0035) and pinned instructions: the operator reads what the Dreamer did, undoes
//! a change, reviews skill proposals, and reads pinned instructions. Only the signed operator
//! reaches these routes.

use std::collections::HashSet;

use axum::{
    extract::{Path, Query, State},
    Json,
};
use rushdino_agent::{
    dreaming::{self, DreamRun},
    pinned_instructions::{PinnedInstruction, PinnedInstructions},
};
use rushdino_common::Result;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{routes::common::LimitQuery, state::AppState};

pub async fn list(
    State(state): State<AppState>,
    Query(query): Query<LimitQuery>,
) -> Result<Json<Value>> {
    let limit = query.limit.unwrap_or(20).clamp(1, 200);
    let runs = dreaming::runs::list(state.pool().as_ref(), limit).await?;
    Ok(Json(json!({"runs": runs})))
}

pub async fn get(State(state): State<AppState>, Path(id): Path<String>) -> Result<Json<DreamRun>> {
    Ok(Json(dreaming::runs::get(state.pool().as_ref(), &id).await?))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UndoRequest {
    reason: String,
}

/// Journal of dream changes, newest first.
pub async fn journal(
    State(state): State<AppState>,
    Query(query): Query<LimitQuery>,
) -> Result<Json<Value>> {
    let limit = query.limit.unwrap_or(100).clamp(1, 500);
    let changes = dreaming::records::journal(state.pool().as_ref(), limit).await?;
    let effects =
        dreaming::measure::effects(state.pool().as_ref(), &state.config().dreaming).await?;
    Ok(Json(json!({"changes": changes, "effects": effects})))
}

/// Brain's changelog, newest first: what the Dreamer applied and the pins Main created.
pub async fn changes(
    State(state): State<AppState>,
    Query(query): Query<LimitQuery>,
) -> Result<Json<Value>> {
    let limit = query.limit.unwrap_or(100).clamp(1, 500);
    let changes = dreaming::records::changelog(state.pool().as_ref(), limit).await?;
    Ok(Json(json!({"changes": changes})))
}

/// Derived Memory records and Guidance items, oldest first.
pub async fn records(State(state): State<AppState>) -> Result<Json<Value>> {
    let records = dreaming::records::list(state.pool().as_ref()).await?;
    let effects =
        dreaming::measure::effects(state.pool().as_ref(), &state.config().dreaming).await?;
    let records: Vec<Value> = records
        .into_iter()
        .map(|record| {
            let effect = effects.get(&record.id).cloned();
            let mut value = json!(record);
            if let Some(effect) = effect {
                value["effect"] = json!(effect);
            }
            value
        })
        .collect();
    Ok(Json(json!({"records": records})))
}

/// Undoes an applied change for a reason; its records return to what they were before it.
pub async fn undo(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(request): Json<UndoRequest>,
) -> Result<Json<dreaming::records::DreamChange>> {
    let change = dreaming::records::undo(state.pool().as_ref(), &id, &request.reason).await?;
    Ok(Json(change))
}

// ---- Pinned Instructions --------------------------------------------------------------------

/// A pin as the client shows it: whether the budget lets it reach its context.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PinView {
    #[serde(flatten)]
    pin: PinnedInstruction,
    /// Whether it fits the delivery budget.
    delivered: bool,
}

fn pin_store(state: &AppState) -> PinnedInstructions {
    PinnedInstructions::new(
        state.pool(),
        state.config().prompt.pinned_instructions_max_chars,
    )
}

pub async fn list_pinned_instructions(State(state): State<AppState>) -> Result<Json<Value>> {
    let store = pin_store(&state);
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

