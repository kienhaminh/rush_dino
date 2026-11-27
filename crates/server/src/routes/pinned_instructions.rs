//! The user's pinned instructions, read-only (docs/features/memory.md): Main creates a pin from
//! the user's words and the Dreamer maintains them. Only the signed operator reaches this route.
use std::collections::HashSet;

use axum::{extract::State, Extension, Json};
use rushdino_agent::pinned_instructions::{PinnedInstruction, PinnedInstructions};
use serde::Serialize;
use serde_json::{json, Value};

use crate::{
    operator::{AuthenticatedOperator, PilotApiError},
    state::AppState,
};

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
