//! Read-only API for team rooms (docs/features/team.md#team-rooms): the app shows a room as a
//! team card in the chat it was opened from.

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use rushdino_agent::{team_room::Rooms, AgentMessageStore};
use rushdino_common::{AppError, Result};

use crate::state::AppState;

const DEFAULT_LIMIT: i64 = 20;
const MAX_LIMIT: i64 = 50;

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListRoomsQuery {
    /// The chat the rooms were opened from.
    pub conversation: Option<String>,
    pub limit: Option<i64>,
}

fn rooms(state: &AppState) -> Rooms {
    Rooms::new(Arc::new(AgentMessageStore::new(state.pool())))
}

/// The rooms opened from one chat with their members, tasks and posts, oldest first; without a
/// chat, the latest rooms without their details.
pub async fn list_rooms(
    State(state): State<AppState>,
    Query(query): Query<ListRoomsQuery>,
) -> Result<Json<Value>> {
    let limit = query.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let rooms = rooms(&state);
    match query
        .conversation
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty())
    {
        Some(conversation) => {
            let items = rooms.list_for_chat(conversation, limit).await?;
            Ok(Json(json!({ "items": items })))
        }
        None => {
            let items = rooms.list_recent(limit).await?;
            Ok(Json(json!({ "items": items })))
        }
    }
}

/// One room with its members, tasks and posts.
pub async fn get_room(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>> {
    let view = rooms(&state)
        .view(&id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("no team room {id}")))?;
    Ok(Json(json!(view)))
}
