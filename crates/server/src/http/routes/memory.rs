//! Endpoints for listing, searching, and archiving shared long-term memories.
use std::str::FromStr;

use axum::{
    Json,
    extract::{Path, Query, State},
};
use rushdino_agent::{
    constants::MEMORY_MAX_SEARCH_LIMIT,
    memory::{MemoryKind, MemoryQuery, MemoryTier},
};
use rushdino_common::{AppError, Result};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{constants::DREAM_LIST_DEFAULT_LIMIT, runtime::dream, state::AppState};

#[derive(Debug, Deserialize)]
pub(crate) struct ListMemoriesQuery {
    pub q: Option<String>,
    pub owner: Option<String>,
    pub tier: Option<String>,
    pub kind: Option<String>,
    pub limit: Option<usize>,
}

pub(crate) async fn list(
    State(state): State<AppState>,
    Query(params): Query<ListMemoriesQuery>,
) -> Result<Json<Value>> {
    let tier = params
        .tier
        .as_deref()
        .map(MemoryTier::from_str)
        .transpose()?;
    let kind = params
        .kind
        .as_deref()
        .map(MemoryKind::from_str)
        .transpose()?;
    let limit = params.limit.unwrap_or(MEMORY_MAX_SEARCH_LIMIT);

    let items = if params.q.as_deref().is_some_and(|s| !s.trim().is_empty()) {
        state
            .memory
            .search(&MemoryQuery {
                query: params.q,
                owner: params.owner,
                tier,
                kind,
                limit,
            })
            .await?
    } else {
        state
            .memory
            .list_active(params.owner.as_deref(), tier, kind, limit)
            .await?
    };

    Ok(Json(json!({ "items": items })))
}

pub(crate) async fn delete(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    if !state.memory.archive(&id).await? {
        return Err(AppError::NotFound(format!("memory '{id}' not found")));
    }
    Ok(Json(json!({ "id": id, "archived": true })))
}

#[derive(Debug, Deserialize)]
pub(crate) struct ListDreamsQuery {
    pub limit: Option<usize>,
}

pub(crate) async fn dreams(
    State(state): State<AppState>,
    Query(params): Query<ListDreamsQuery>,
) -> Result<Json<Value>> {
    let limit = params.limit.unwrap_or(DREAM_LIST_DEFAULT_LIMIT);
    let items = state.dreams.list_recent(limit).await?;
    Ok(Json(json!({ "items": items })))
}

pub(crate) async fn dream(State(state): State<AppState>) -> Result<Json<Value>> {
    let run = dream::run_now(&state).await?;
    Ok(Json(serde_json::to_value(run).unwrap_or_default()))
}
