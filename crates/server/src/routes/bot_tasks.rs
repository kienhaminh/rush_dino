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

/// Resolve names only for operator responses. json_each retains each card's array
/// index, so filtered lists need neither a second lookup nor a fixed bind limit.
async fn decorate_origins(pool: &sqlx::SqlitePool, items: &mut [Value]) -> Result<()> {
    if items.is_empty() {
        return Ok(());
    }
    // Use the response's normalized labels, even if a concurrent edit changes them.
    let cards: Vec<_> = items
        .iter()
        .map(|item| (&item["id"], &item["labels"]))
        .collect();
    let rows = sqlx::query(
        "SELECT card.key AS idx, g.id AS originGroupId, g.title AS groupName,
                s.id AS spaceId, s.name AS spaceName
         FROM json_each(?) card
         JOIN bot_tasks t ON t.id = json_extract(card.value, '$[0]')
         LEFT JOIN group_chats g ON g.id = t.origin_group_id
         LEFT JOIN spaces s ON s.id = COALESCE((
             SELECT f.space_id
             FROM json_each(card.value, '$[1]') label
             JOIN space_files f ON f.id = substr(label.value, length('space-file:') + 1)
             WHERE label.value GLOB 'space-file:*'
             ORDER BY label.key LIMIT 1
         ), g.space_id)
         WHERE g.id IS NOT NULL OR s.id IS NOT NULL",
    )
    .bind(json!(cards).to_string())
    .fetch_all(pool)
    .await?;
    for row in rows {
        use sqlx::Row;
        let item = &mut items[row.try_get::<i64, _>("idx")? as usize];
        for field in ["originGroupId", "groupName", "spaceId", "spaceName"] {
            if let Some(value) = row.try_get::<Option<String>, _>(field)? {
                item[field] = Value::String(value);
            }
        }
    }
    Ok(())
}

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
    decorate_origins(&state.pool(), &mut items).await?;
    decorate_evidence(&state.pool(), &mut items).await?;
    let purged = task_retention::stats(&state.pool(), chrono::Utc::now()).await?;
    let summaries = store.comment_summaries().await?;
    decorate_comment_summaries(&mut items, &summaries);
    Ok(Json(json!({ "items": items,"purged":purged })))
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
    operator_task(&state, &store, task).await
}

async fn operator_task(
    state: &AppState,
    store: &BotTaskStore,
    task: BotTask,
) -> Result<Json<Value>> {
    let mut value = json!(task);
    rushdino_agent::task_waits::decorate(&state.pool(), std::slice::from_mut(&mut value)).await?;
    let summaries = store.comment_summaries().await?;
    decorate_origins(&state.pool(), std::slice::from_mut(&mut value)).await?;
    decorate_evidence(&state.pool(), std::slice::from_mut(&mut value)).await?;
    decorate_comment_summaries(std::slice::from_mut(&mut value), &summaries);
    Ok(Json(value))
}

pub async fn update_task(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(mut payload): Json<UpdateBotTaskInput>,
) -> Result<Json<Value>> {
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
    operator_task(&state, &store, task).await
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

pub(super) async fn task_evidence(pool: &sqlx::SqlitePool, id: &str) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT j.value FROM task_evidence e JOIN json_each(e.urls_json) j WHERE e.task_id=?",
    )
    .bind(id)
    .fetch_all(pool)
    .await?)
}

async fn decorate_evidence(pool: &sqlx::SqlitePool, cards: &mut [Value]) -> Result<()> {
    use sqlx::Row;
    let ids: Vec<_> = cards.iter().map(|v| &v["id"]).collect();
    let rows=sqlx::query("SELECT k.key AS idx,e.summary,e.urls_json,e.merged_json,c.confirmed_by,c.confirmed_at
        FROM json_each(?) k LEFT JOIN task_evidence e ON e.task_id=k.value
        LEFT JOIN bot_task_confirmations c ON c.task_id=k.value WHERE e.task_id IS NOT NULL OR c.confirmed_by IS NOT NULL")
        .bind(json!(ids).to_string()).fetch_all(pool).await?;
    for row in rows {
        let card = &mut cards[row.try_get::<i64, _>("idx")? as usize];
        for (field, col) in [
            ("summary", "summary"),
            ("confirmedBy", "confirmed_by"),
            ("confirmedAt", "confirmed_at"),
        ] {
            if let Some(val) = row.try_get::<Option<String>, _>(col)? {
                card[field] = json!(val);
            }
        }
        for (field, col) in [("evidence", "urls_json"), ("mergedPrs", "merged_json")] {
            if let Some(raw) = row.try_get::<Option<String>, _>(col)? {
                card[field] =
                    serde_json::from_str(&raw).map_err(|e| AppError::Agent(e.to_string()))?;
            }
        }
    }
    Ok(())
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct LinkEvidence {
    url: String,
}
pub async fn link_evidence(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(input): Json<LinkEvidence>,
) -> Result<Json<Value>> {
    rushdino_agent::task_evidence::record(&state.pool(), &id, None, &[input.url]).await?;
    Ok(Json(json!({"id":id})))
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct KeepRequest {
    keep: bool,
}
pub async fn keep(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(input): Json<KeepRequest>,
) -> Result<Json<Value>> {
    rushdino_agent::task_retention::set_keep(&state.pool(), &id, input.keep).await?;
    Ok(Json(json!({"id":id,"keep":input.keep})))
}

use rushdino_agent::task_retention::{self, Policy};
pub async fn retention(State(state): State<AppState>) -> Result<Json<Policy>> {
    Ok(Json(task_retention::policy(&state.pool()).await?))
}
pub async fn set_retention(
    State(state): State<AppState>,
    Json(policy): Json<Policy>,
) -> Result<Json<Policy>> {
    Ok(Json(
        task_retention::set_policy(&state.pool(), policy).await?,
    ))
}
