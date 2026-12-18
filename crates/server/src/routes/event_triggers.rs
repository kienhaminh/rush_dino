//! Operator CRUD, manual/webhook-fire and condition-test routes for event triggers.

use axum::{
    extract::{Path, Query, State},
    Json,
};
use serde::{Deserialize, Serialize};

use rushdino_agent::{
    CreateEventTriggerInput, EventTrigger, EventTriggerDelivery, FireEventTriggerInput,
    FireEventTriggerOutcome, TestEventTriggerInput, TestEventTriggerOutcome,
    UpdateEventTriggerInput,
};
use rushdino_common::Result;

use crate::{
    routes::common::{DeleteAck, LimitQuery},
    state::AppState,
};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListEventTriggersQuery {
    pub target_bot_id: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListEventTriggersResponse {
    pub items: Vec<EventTrigger>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListEventTriggerDeliveriesResponse {
    pub items: Vec<EventTriggerDelivery>,
}

pub async fn list_triggers(
    State(state): State<AppState>,
    Query(query): Query<ListEventTriggersQuery>,
) -> Result<Json<ListEventTriggersResponse>> {
    let engine = state.engine()?;
    let items = engine
        .list_event_triggers(
            crate::agent_workspace_service::optional_bot_filter(
                &state,
                query.target_bot_id.as_deref(),
            )
            .await?
            .as_deref(),
        )
        .await?;
    Ok(Json(ListEventTriggersResponse { items }))
}

pub async fn create_trigger(
    State(state): State<AppState>,
    Json(input): Json<CreateEventTriggerInput>,
) -> Result<Json<EventTrigger>> {
    let engine = state.engine()?;
    Ok(Json(engine.create_event_trigger(input).await?))
}

pub async fn update_trigger(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(input): Json<UpdateEventTriggerInput>,
) -> Result<Json<EventTrigger>> {
    let engine = state.engine()?;
    Ok(Json(engine.update_event_trigger(&id, input).await?))
}

pub async fn delete_trigger(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<DeleteAck>> {
    let engine = state.engine()?;
    engine.delete_event_trigger(&id).await?;
    Ok(Json(DeleteAck::new(id)))
}

pub async fn fire_trigger(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(input): Json<FireEventTriggerInput>,
) -> Result<Json<FireEventTriggerOutcome>> {
    let engine = state.engine()?;
    Ok(Json(engine.fire_event_trigger(&id, input).await?))
}

pub async fn test_trigger(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(input): Json<TestEventTriggerInput>,
) -> Result<Json<TestEventTriggerOutcome>> {
    let engine = state.engine()?;
    Ok(Json(engine.test_event_trigger(&id, input).await?))
}

pub async fn list_deliveries(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Query(query): Query<LimitQuery>,
) -> Result<Json<ListEventTriggerDeliveriesResponse>> {
    let engine = state.engine()?;
    let items = engine
        .list_event_trigger_deliveries(&id, query.limit.unwrap_or(50))
        .await?;
    Ok(Json(ListEventTriggerDeliveriesResponse { items }))
}
