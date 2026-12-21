//! Dreams (ADR 0035) and pinned instructions: the operator reads what the Dreamer did, undoes
//! a change, reviews skill proposals, and reads pinned instructions. Only the signed operator
//! reaches these routes.

use std::collections::HashSet;

use axum::{
    extract::{Path, Query, State},
    Json,
};
use rushdino_agent::pinned_instructions::{PinnedInstruction, PinnedInstructions};
use rushdino_common::Result;
use rushdino_dreaming::{self as dreaming, DreamRun};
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

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResolveCollisionRequest {
    resolution: dreaming::records::CollisionResolution,
    reason: Option<String>,
}

/// Unresolved `near_collision` entries where both conflicting records remain live.
pub async fn list_collisions(State(state): State<AppState>) -> Result<Json<Value>> {
    let collisions = dreaming::records::list_collisions(state.pool().as_ref()).await?;
    Ok(Json(json!({"collisions": collisions})))
}

/// Resolves an unresolved `near_collision` entry (`keep_both`, `keep_new`, or `keep_existing`).
pub async fn resolve_collision(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(request): Json<ResolveCollisionRequest>,
) -> Result<Json<dreaming::records::DreamChange>> {
    let change = dreaming::records::resolve_collision(
        state.pool().as_ref(),
        &id,
        request.resolution,
        request.reason.as_deref(),
    )
    .await?;
    Ok(Json(change))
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
    // Team rows report delivery to Main; personal rows report delivery to their owner.
    let primary = rushdino_common::bot_identity::main_id(&state.pool()).await?;
    let owners: HashSet<&str> = pins
        .iter()
        .map(|pin| {
            if pin.scope_owner.is_empty() {
                primary.as_str()
            } else {
                pin.scope_owner.as_str()
            }
        })
        .collect();
    let mut delivered = HashSet::new();
    for owner in owners {
        for pin in store.delivered_for(owner).await? {
            if (pin.scope_owner.is_empty() && owner == primary) || pin.scope_owner == owner {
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

// ---- Self-Improvement Memory (SIM) & Skill Proposals -----------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SimQuery {
    target_scope: Option<String>,
    limit: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DecideSkillProposalRequest {
    decision: String,
}

pub async fn list_sim(
    State(state): State<AppState>,
    Query(query): Query<SimQuery>,
) -> Result<Json<Value>> {
    let limit = query.limit.unwrap_or(100).clamp(1, 500);
    let entries =
        dreaming::sim::list(state.pool().as_ref(), query.target_scope.as_deref(), limit).await?;
    Ok(Json(json!({"entries": entries})))
}

pub async fn list_skill_proposals(
    State(state): State<AppState>,
) -> Result<Json<dreaming::skill_proposals::SkillProposalList>> {
    Ok(Json(
        dreaming::skill_proposals::list(state.pool().as_ref()).await?,
    ))
}

pub async fn decide_skill_proposal(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(request): Json<DecideSkillProposalRequest>,
) -> Result<Json<dreaming::skill_proposals::SkillProposal>> {
    let home = state.config().data_dir.clone();
    let decided =
        dreaming::skill_proposals::decide(state.pool().as_ref(), &home, &id, &request.decision)
            .await?;
    Ok(Json(decided))
}

pub async fn apply_skill_proposal(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<dreaming::skill_proposals::SkillProposal>> {
    let home = state.config().data_dir.clone();
    let applied = dreaming::skill_proposals::apply(state.pool().as_ref(), &home, &id).await?;
    Ok(Json(applied))
}

// ---- Health Digest, Learning Agenda & Quarantined Research Briefs ----------------------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgendaQuery {
    status: Option<String>,
    limit: Option<i64>,
}

pub async fn health_digest(
    State(state): State<AppState>,
) -> Result<Json<dreaming::measure::DreamHealthDigest>> {
    let settings = state.config().dreaming.clone();
    let digest = dreaming::measure::health_digest(state.pool().as_ref(), &settings).await?;
    Ok(Json(digest))
}

pub async fn list_learning_agenda(
    State(state): State<AppState>,
    Query(query): Query<AgendaQuery>,
) -> Result<Json<Value>> {
    let limit = query.limit.unwrap_or(50).clamp(1, 200);
    let items =
        dreaming::research::list_agenda(state.pool().as_ref(), query.status.as_deref(), limit)
            .await?;
    Ok(Json(json!({"items": items})))
}

pub async fn enqueue_learning_agenda(
    State(state): State<AppState>,
    Json(input): Json<dreaming::research::NewAgendaItemInput>,
) -> Result<Json<dreaming::research::LearningAgendaItem>> {
    let item = dreaming::research::enqueue_agenda(state.pool().as_ref(), input).await?;
    Ok(Json(item))
}

pub async fn dismiss_learning_agenda(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<dreaming::research::LearningAgendaItem>> {
    let item = dreaming::research::dismiss_agenda(state.pool().as_ref(), &id).await?;
    Ok(Json(item))
}

pub async fn list_research_briefs(
    State(state): State<AppState>,
    Query(query): Query<LimitQuery>,
) -> Result<Json<Value>> {
    let limit = query.limit.unwrap_or(50).clamp(1, 200);
    let briefs = dreaming::research::list_briefs(state.pool().as_ref(), limit).await?;
    Ok(Json(json!({"briefs": briefs})))
}
