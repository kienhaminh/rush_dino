//! Dreams (ADR 0035): the operator triggers one for a scope and reads their outcomes. Only the
//! signed operator reaches these routes.
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    Extension, Json,
};
use rushdino_agent::{
    dreaming::{self, DreamRun, DreamScope, DreamTrigger},
    observations::ObservationStore,
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    orchestration::{AuthenticatedOperator, PilotApiError},
    state::AppState,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StartRequest {
    scope: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListQuery {
    scope: Option<String>,
    limit: Option<i64>,
}

pub async fn start(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Json(request): Json<StartRequest>,
) -> std::result::Result<(StatusCode, Json<Value>), PilotApiError> {
    state.orchestration.owner(principal)?;
    let scope = DreamScope::parse(&request.scope)?;
    let run = state
        .engine()?
        .dreamer(&scope)
        .await?
        .start(
            scope,
            DreamTrigger::Manual,
            state.config().dreaming.clone(),
            crate::idle_pending_epochs::after_dream(state.runtime.clone()),
        )
        .await?;
    Ok((StatusCode::ACCEPTED, Json(json!({"run": run}))))
}

pub async fn list(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Query(query): Query<ListQuery>,
) -> std::result::Result<Json<Value>, PilotApiError> {
    state.orchestration.owner(principal)?;
    let scope = DreamScope::parse(query.scope.as_deref().unwrap_or("global"))?;
    let limit = query.limit.unwrap_or(20).clamp(1, 200);
    let runs = dreaming::runs::list(state.pool().as_ref(), &scope, limit).await?;
    Ok(Json(json!({"runs": runs})))
}

pub async fn get(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path(id): Path<String>,
) -> std::result::Result<Json<DreamRun>, PilotApiError> {
    state.orchestration.owner(principal)?;
    Ok(Json(dreaming::runs::get(state.pool().as_ref(), &id).await?))
}

/// The Observations a dream extracted, oldest first.
pub async fn observations(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path(id): Path<String>,
) -> std::result::Result<Json<Value>, PilotApiError> {
    state.orchestration.owner(principal)?;
    dreaming::runs::get(state.pool().as_ref(), &id).await?;
    let observations = ObservationStore::new(state.pool().clone())
        .by_dream(&id)
        .await?;
    Ok(Json(json!({"observations": observations})))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ApproveRequest {
    /// The record version the operator saw; approval refuses when it moved on.
    expected_version: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RejectRequest {
    reason: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkillProposalDecision {
    decision: String,
}

pub async fn pending_skill_reviews(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
) -> std::result::Result<Json<Value>, PilotApiError> {
    state.orchestration.owner(principal)?;
    let proposals = dreaming::runs::pending_skill_reviews(state.pool().as_ref()).await?;
    Ok(Json(json!({"proposals": proposals})))
}

pub async fn skill_proposals(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Query(query): Query<ListQuery>,
) -> std::result::Result<Json<Value>, PilotApiError> {
    state.orchestration.owner(principal)?;
    let scope = DreamScope::parse(query.scope.as_deref().unwrap_or("global"))?;
    let proposals = dreaming::skill_proposals::list(state.pool().as_ref(), &scope).await?;
    Ok(Json(json!(proposals)))
}

pub async fn decide_skill_proposal(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path(id): Path<String>,
    Json(request): Json<SkillProposalDecision>,
) -> std::result::Result<Json<dreaming::skill_proposals::SkillProposal>, PilotApiError> {
    state.orchestration.owner(principal)?;
    Ok(Json(
        dreaming::skill_proposals::decide(
            state.pool().as_ref(),
            &state.config().data_dir,
            &id,
            &request.decision,
        )
        .await?,
    ))
}

/// A scope's journal of dream changes, newest first.
pub async fn journal(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Query(query): Query<ListQuery>,
) -> std::result::Result<Json<Value>, PilotApiError> {
    state.orchestration.owner(principal)?;
    let scope = DreamScope::parse(query.scope.as_deref().unwrap_or("global"))?;
    let limit = query.limit.unwrap_or(100).clamp(1, 500);
    let changes = dreaming::records::journal(state.pool().as_ref(), &scope, limit).await?;
    let effects =
        dreaming::measure::effects(state.pool().as_ref(), &scope, &state.config().dreaming).await?;
    Ok(Json(json!({"changes": changes, "effects": effects})))
}

/// A scope's derived Memory records and Guidance items, oldest first.
pub async fn records(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Query(query): Query<ListQuery>,
) -> std::result::Result<Json<Value>, PilotApiError> {
    state.orchestration.owner(principal)?;
    let scope = DreamScope::parse(query.scope.as_deref().unwrap_or("global"))?;
    let records = dreaming::records::list(state.pool().as_ref(), &scope).await?;
    let effects =
        dreaming::measure::effects(state.pool().as_ref(), &scope, &state.config().dreaming).await?;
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

pub async fn cases(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path(id): Path<String>,
) -> std::result::Result<Json<Value>, PilotApiError> {
    state.orchestration.owner(principal)?;
    let cases = dreaming::records::cases(state.pool().as_ref(), &id).await?;
    Ok(Json(json!({"cases": cases})))
}

pub async fn approve(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path(id): Path<String>,
    Json(request): Json<ApproveRequest>,
) -> std::result::Result<Json<dreaming::records::DreamChange>, PilotApiError> {
    state.orchestration.owner(principal)?;
    let change = dreaming::records::approve(
        state.pool().as_ref(),
        &state.config().data_dir,
        &id,
        request.expected_version,
    )
    .await?;
    if let Some(engine) = state.engine_opt() {
        engine.invalidate_pending_epoch_cache();
    }
    Ok(Json(change))
}

pub async fn reject(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path(id): Path<String>,
    Json(request): Json<RejectRequest>,
) -> std::result::Result<Json<dreaming::records::DreamChange>, PilotApiError> {
    state.orchestration.owner(principal)?;
    Ok(Json(
        dreaming::records::reject(state.pool().as_ref(), &id, &request.reason).await?,
    ))
}

/// Undoes an applied change for a reason; its records return to what they were before it.
pub async fn undo(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path(id): Path<String>,
    Json(request): Json<RejectRequest>,
) -> std::result::Result<Json<dreaming::records::DreamChange>, PilotApiError> {
    state.orchestration.owner(principal)?;
    let change = dreaming::records::undo(state.pool().as_ref(), &id, &request.reason).await?;
    if let Some(engine) = state.engine_opt() {
        engine.invalidate_pending_epoch_cache();
    }
    Ok(Json(change))
}

/// The Main turns measured for a Guidance item, oldest first.
pub async fn measurements(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path(id): Path<String>,
) -> std::result::Result<Json<Value>, PilotApiError> {
    state.orchestration.owner(principal)?;
    let measurements = dreaming::measure::list(state.pool().as_ref(), &id).await?;
    Ok(Json(json!({"measurements": measurements})))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LabelRequest {
    opportunity: bool,
    complied: bool,
}

/// Records the operator's hand label of a measured turn, to calibrate Jev against.
pub async fn label(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path(id): Path<String>,
    Json(request): Json<LabelRequest>,
) -> std::result::Result<Json<dreaming::measure::Measurement>, PilotApiError> {
    state.orchestration.owner(principal)?;
    Ok(Json(
        dreaming::measure::label(
            state.pool().as_ref(),
            &id,
            request.opportunity,
            request.complied,
        )
        .await?,
    ))
}

/// How Jev's Guidance judgments of a scope agree with the hand-labeled sample.
pub async fn calibration(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Query(query): Query<ListQuery>,
) -> std::result::Result<Json<dreaming::measure::Calibration>, PilotApiError> {
    state.orchestration.owner(principal)?;
    let scope = DreamScope::parse(query.scope.as_deref().unwrap_or("global"))?;
    Ok(Json(
        dreaming::measure::calibration(state.pool().as_ref(), &scope).await?,
    ))
}
