use axum::{
    extract::{Path, Query, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use rushdino_agent::{
    team_hierarchy::HierarchyStore, BotTask, BotTaskNote, BotTaskStatus, BotTaskStore,
    CreateBotTaskInput, TaskCommentSummary, UpdateBotTaskInput,
};
use rushdino_common::{AppError, Result};

use crate::{
    agent_workspace_service::{dispatch_board_task, post_board_comment, validate_assigned_agent},
    routes::common::DeleteAck,
    state::AppState,
};

fn decorate_comment_summaries(
    items: &mut [Value],
    summaries: &std::collections::HashMap<String, TaskCommentSummary>,
) {
    for item in items {
        let Some(obj) = item.as_object_mut() else {
            continue;
        };
        let Some(id) = obj.get("id").and_then(Value::as_str) else {
            continue;
        };
        let summary = summaries.get(id);
        obj.insert(
            "commentCount".to_owned(),
            json!(summary.map_or(0, |s| s.comment_count)),
        );
        obj.insert(
            "needsOperatorReply".to_owned(),
            json!(summary.is_some_and(|s| s.needs_operator_reply)),
        );
    }
}

#[derive(Debug, Default, Deserialize)]
pub struct ListTasksQuery {
    pub status: Option<String>,
    pub agent: Option<String>,
    pub q: Option<String>,
}

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DispatchTaskRequest {
    pub agent_id: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateBoardGrantRequest {
    pub delegate: String,
    pub board: String,
    pub scope: String,
    pub expires_at: String,
}

/// These handlers must only be mounted in the signed operator API.
pub async fn list_board_grants(State(state): State<AppState>) -> Result<Json<Value>> {
    let items = HierarchyStore::new(state.pool())
        .list_board_grants()
        .await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn create_board_grant(
    State(state): State<AppState>,
    Json(payload): Json<CreateBoardGrantRequest>,
) -> Result<Json<rushdino_agent::team_hierarchy::BoardGrant>> {
    let grant = HierarchyStore::new(state.pool())
        .create_board_grant(
            &payload.delegate,
            &payload.board,
            &payload.scope,
            &payload.expires_at,
        )
        .await?;
    Ok(Json(grant))
}

pub async fn revoke_board_grant(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<DeleteAck>> {
    HierarchyStore::new(state.pool())
        .revoke_board_grant(&id)
        .await?;
    Ok(Json(DeleteAck::new(id)))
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
    let mut items: Vec<Value> = items.into_iter().map(|item| json!(item)).collect();
    rushdino_agent::task_waits::decorate(&state.pool(), &mut items).await?;
    let summaries = store.comment_summaries().await?;
    decorate_comment_summaries(&mut items, &summaries);
    Ok(Json(json!({ "items": items })))
}

pub async fn create_task(
    State(state): State<AppState>,
    Json(mut payload): Json<CreateBotTaskInput>,
) -> Result<Json<BotTask>> {
    if let Some(agent) = payload
        .assigned_agent
        .as_mut()
        .filter(|a| !a.trim().is_empty())
    {
        *agent = validate_assigned_agent(&state, agent).await?;
    }
    let store = BotTaskStore::new(state.pool());
    let task = store.create(payload).await?;
    operator_touched(&state, task.assigned_agent.as_deref()).await?;
    Ok(Json(task))
}

/// The operator changed a bot's board, so its auto-pull run starts over.
pub(super) async fn operator_touched(state: &AppState, bot: Option<&str>) -> Result<()> {
    if let Some(bot) = bot {
        HierarchyStore::new(state.pool())
            .reset_autopull_streak(bot)
            .await?;
    }
    Ok(())
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AddNoteRequest {
    pub body: String,
    #[serde(default)]
    pub reply_to_note_id: Option<String>,
}

pub async fn list_notes(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    let items: Vec<BotTaskNote> = BotTaskStore::new(state.pool()).notes(&id).await?;
    Ok(Json(json!({ "items": items })))
}

/// POST /api/tasks/:id/notes — saves a comment, parses @mentions, and wakes targeted bots.
pub async fn add_note(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<AddNoteRequest>,
) -> Result<Json<BotTaskNote>> {
    let note = post_board_comment(
        &state,
        &id,
        &payload.body,
        payload.reply_to_note_id.as_deref(),
    )
    .await?;
    let task = BotTaskStore::new(state.pool()).get(&id).await?;
    operator_touched(
        &state,
        task.as_ref().and_then(|t| t.assigned_agent.as_deref()),
    )
    .await?;
    Ok(Json(note))
}

pub async fn get_task(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    let store = BotTaskStore::new(state.pool());
    let task = store
        .get(&id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("unknown task: {id}")))?;
    let mut value = json!(task);
    rushdino_agent::task_waits::decorate(&state.pool(), std::slice::from_mut(&mut value)).await?;
    let summaries = store.comment_summaries().await?;
    decorate_comment_summaries(std::slice::from_mut(&mut value), &summaries);
    Ok(Json(value))
}

pub async fn update_task(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(mut payload): Json<UpdateBotTaskInput>,
) -> Result<Json<BotTask>> {
    if let Some(agent) = payload
        .assigned_agent
        .as_mut()
        .filter(|a| !a.trim().is_empty())
    {
        *agent = validate_assigned_agent(&state, agent).await?;
    }
    let store = BotTaskStore::new(state.pool());
    let task = store.update(&id, payload).await?;
    operator_touched(&state, task.assigned_agent.as_deref()).await?;
    Ok(Json(task))
}

pub async fn delete_task(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<DeleteAck>> {
    let store = BotTaskStore::new(state.pool());
    if !store.delete(&id).await? {
        return Err(AppError::NotFound(format!("unknown task: {id}")));
    }
    Ok(Json(DeleteAck::new(id)))
}

pub async fn delete_completed_task(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<DeleteAck>> {
    BotTaskStore::new(state.pool())
        .delete_completed(&id)
        .await?;
    Ok(Json(DeleteAck::new(id)))
}

pub async fn dispatch_task(
    Path(id): Path<String>,
    State(state): State<AppState>,
    payload: Option<Json<DispatchTaskRequest>>,
) -> Result<Json<Value>> {
    let body = payload.map(|Json(v)| v).unwrap_or_default();
    Ok(Json(
        dispatch_board_task(&state, &id, body.agent_id.as_deref()).await?,
    ))
}
