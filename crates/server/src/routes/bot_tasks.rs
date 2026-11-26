use axum::{
    extract::{Path, Query, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use rushdino_agent::{
    agent_message_store::{AgentMessageState, AgentMessageStore, SendMessageOptions},
    team_ops::{normalize_agent_name, AssignWorkInput, OPERATOR_ID},
    BotTask, BotTaskStatus, BotTaskStore, CreateBotTaskInput, UpdateBotTaskInput,
};
use rushdino_common::{AppError, Result};

use super::agents::offline_agent_manager;
use crate::state::AppState;

#[derive(Debug, Default, Deserialize)]
pub struct ListTasksQuery {
    pub status: Option<String>,
    pub agent: Option<String>,
    pub q: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchTaskRequest {
    pub agent_id: Option<String>,
    pub model_tier: Option<String>,
}

async fn validate_assigned_agent(state: &AppState, raw: Option<&str>) -> Result<()> {
    let Some(agent) = raw.map(normalize_agent_name).filter(|s| !s.is_empty()) else {
        return Ok(());
    };
    let exists = match state.engine_opt() {
        Some(engine) => engine.agent_manager().get(&agent).is_some(),
        None => offline_agent_manager(state).await?.get(&agent).is_some(),
    };
    if !exists {
        return Err(AppError::Validation(format!("unknown agent: {agent}")));
    }
    Ok(())
}

pub async fn list_tasks(
    State(state): State<AppState>,
    Query(query): Query<ListTasksQuery>,
) -> Result<Json<Value>> {
    let status = query
        .status
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(BotTaskStatus::parse)
        .transpose()?;
    let store = BotTaskStore::new(state.pool());
    let items = store
        .list(status, query.agent.as_deref(), query.q.as_deref())
        .await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn create_task(
    State(state): State<AppState>,
    caller: crate::routes::RequestCaller,
    Json(mut payload): Json<CreateBotTaskInput>,
) -> Result<Json<BotTask>> {
    if payload
        .created_by
        .as_deref()
        .is_none_or(|value| value.trim().is_empty())
    {
        if let Some(actor) = caller
            .caller()
            .map(|c| c.actor)
            .filter(|actor| !actor.trim().is_empty())
        {
            payload.created_by = Some(actor);
        }
    }
    validate_assigned_agent(&state, payload.assigned_agent.as_deref()).await?;
    let store = BotTaskStore::new(state.pool());
    let task = store.create(payload).await?;
    Ok(Json(task))
}

pub async fn get_task(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<BotTask>> {
    let store = BotTaskStore::new(state.pool());
    let task = store
        .get(&id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("unknown task: {id}")))?;
    Ok(Json(task))
}

pub async fn update_task(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<UpdateBotTaskInput>,
) -> Result<Json<BotTask>> {
    validate_assigned_agent(&state, payload.assigned_agent.as_deref()).await?;
    let store = BotTaskStore::new(state.pool());
    let task = store.update(&id, payload).await?;
    Ok(Json(task))
}

pub async fn delete_task(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    let store = BotTaskStore::new(state.pool());
    if !store.delete(&id).await? {
        return Err(AppError::NotFound(format!("unknown task: {id}")));
    }
    Ok(Json(json!({ "deleted": true, "id": id })))
}

pub async fn dispatch_task(
    Path(id): Path<String>,
    State(state): State<AppState>,
    caller: crate::routes::RequestCaller,
    payload: Option<Json<DispatchTaskRequest>>,
) -> Result<Json<Value>> {
    let store = BotTaskStore::new(state.pool());
    let task = store
        .get(&id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("unknown task: {id}")))?;
    let body = payload.map(|Json(v)| v).unwrap_or_default();
    let target_agent = body
        .agent_id
        .as_deref()
        .map(normalize_agent_name)
        .filter(|s| !s.is_empty())
        .or_else(|| task.assigned_agent.clone())
        .ok_or_else(|| AppError::Validation("choose an assigned bot before dispatching".into()))?;

    let mut prompt = format!("[Board task: {}]", task.title);
    if !task.description.trim().is_empty() {
        prompt.push_str("\n\n");
        prompt.push_str(task.description.trim());
    }
    if let Some(proof) = task
        .expected_proof
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        prompt.push_str("\n\nExpected proof: ");
        prompt.push_str(proof);
    }

    let message_id = if let Some(engine) = state.engine_opt() {
        let work = engine.assign_work_to_agent(AssignWorkInput {
            agent_id: target_agent.clone(),
            message: prompt,
            model_tier: body.model_tier,
        });
        let record = match caller.caller() {
            Some(caller) => {
                rushdino_agent::tools::bash::with_tool_execution_context(caller.context(), work)
                    .await?
            }
            None => work.await?,
        };
        record.assignment_id
    } else {
        let manager = offline_agent_manager(&state).await?;
        let teammate = manager
            .get(&target_agent)
            .ok_or_else(|| AppError::Validation(format!("unknown agent: {target_agent}")))?;
        let messages = AgentMessageStore::new(state.pool());
        let delivered = messages
            .send_structured(SendMessageOptions {
                from: OPERATOR_ID.to_owned(),
                to: target_agent.clone(),
                content: prompt,
                state: if teammate.inbox_enabled {
                    AgentMessageState::Pending
                } else {
                    AgentMessageState::Processed
                },
                kind: Some("assignment".to_owned()),
                ..Default::default()
            })
            .await?;
        delivered.id
    };

    let updated = store
        .mark_dispatched(&task.id, &target_agent, &message_id)
        .await?;
    Ok(Json(json!({
        "task": updated,
        "messageId": message_id,
    })))
}
