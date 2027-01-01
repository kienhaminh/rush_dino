//! Conversation listing, message snapshots, pagination, SSE streaming, compaction, and reset
//! backed directly by `rushdino_agent::session::SessionStore`.
use std::convert::Infallible;

use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderValue, header},
    response::{
        IntoResponse, Response,
        sse::{Event, KeepAlive, Sse},
    },
};
use futures::stream;
use rushdino_agent::session::{SessionMeta, StoredMessage};
use rushdino_common::{
    AppError, Result,
    models::{DESKTOP_CONVERSATION_ID, LOCAL_CONVERSATION_OWNER_ID},
};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    constants::{DEFAULT_SNAPSHOT_LIMIT, SSE_KEEPALIVE_INTERVAL},
    runtime::ConversationEvent,
    state::AppState,
};

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CreateConversationRequest {
    pub title: Option<String>,
    pub source: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct UpdatesQuery {
    #[allow(dead_code)]
    pub cursor: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct MessagesQuery {
    pub before: String,
    pub limit: Option<i64>,
}

pub(crate) async fn list(State(state): State<AppState>) -> Result<Json<Value>> {
    let sessions = state.store.list_sessions().await?;
    let items: Vec<Value> = sessions.into_iter().map(session_summary_json).collect();
    Ok(Json(json!({ "items": items })))
}

pub(crate) async fn create(
    State(state): State<AppState>,
    Json(payload): Json<CreateConversationRequest>,
) -> Result<Json<Value>> {
    let id = Uuid::new_v4().to_string();
    let title = payload
        .title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .unwrap_or("New conversation");
    state.store.set_title(&id, title).await?;
    let sessions = state.store.list_sessions().await?;
    let created = sessions
        .into_iter()
        .find(|s| s.id == id)
        .ok_or_else(|| AppError::Agent("created session disappeared".into()))?;
    let mut obj = session_summary_json(created);
    if let Some(source) = payload.source.as_deref().filter(|s| !s.trim().is_empty()) {
        obj["source"] = json!(source);
    }
    Ok(Json(obj))
}

pub(crate) async fn updates(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Query(_query): Query<UpdatesQuery>,
) -> Result<Json<Value>> {
    let stored = state
        .store
        .load_full_history(&id, None, DEFAULT_SNAPSHOT_LIMIT)
        .await?;
    let older_cursor = older_cursor_for(&state, &id, stored.first().map(|m| m.seq)).await?;
    let cursor = stored
        .last()
        .map(|m| m.seq.to_string())
        .unwrap_or_else(|| "0".to_owned());
    let messages: Vec<Value> = stored.into_iter().map(display_message_json).collect();
    let active_run = state.bus.active_run_for(&id);

    Ok(Json(json!({
        "kind": "snapshot",
        "id": id,
        "cursor": cursor,
        "messages": messages,
        "olderCursor": older_cursor,
        "state": {
            "activeRun": active_run,
            "pendingInputRequests": [],
            "epochId": state.epoch_id,
        }
    })))
}

pub(crate) async fn messages(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Query(query): Query<MessagesQuery>,
) -> Result<Json<Value>> {
    let before_seq = query
        .before
        .trim()
        .parse::<i64>()
        .map_err(|_| AppError::Validation(format!("invalid cursor '{}'", query.before)))?;
    let limit = query.limit.unwrap_or(100).clamp(1, 500);
    let stored = state
        .store
        .load_full_history(&id, Some(before_seq), limit)
        .await?;
    let older_cursor = older_cursor_for(&state, &id, stored.first().map(|m| m.seq)).await?;
    let messages: Vec<Value> = stored.into_iter().map(display_message_json).collect();

    Ok(Json(json!({
        "id": id,
        "messages": messages,
        "olderCursor": older_cursor,
    })))
}

pub(crate) async fn events(Path(id): Path<String>, State(state): State<AppState>) -> Response {
    let rx = state.bus.subscribe(&id);
    let shutdown = state.shutdown.clone();
    let stream = stream::unfold((rx, shutdown), |(mut rx, shutdown)| async move {
        let received = tokio::select! {
            biased;
            () = shutdown.cancelled() => return None,
            msg = rx.recv() => msg,
        };
        match received {
            Ok(ConversationEvent::Changed) => Some((
                Ok::<_, Infallible>(Event::default().event("changed").data("{}")),
                (rx, shutdown),
            )),
            Ok(ConversationEvent::Delta(delta)) => {
                let payload = serde_json::to_string(&delta).unwrap_or_else(|_| "{}".to_owned());
                Some((
                    Ok::<_, Infallible>(Event::default().event("delta").data(payload)),
                    (rx, shutdown),
                ))
            }
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => Some((
                Ok::<_, Infallible>(Event::default().event("changed").data("{}")),
                (rx, shutdown),
            )),
            Err(tokio::sync::broadcast::error::RecvError::Closed) => None,
        }
    });

    let mut response = Sse::new(stream)
        .keep_alive(
            KeepAlive::new()
                .interval(SSE_KEEPALIVE_INTERVAL)
                .text("keepalive"),
        )
        .into_response();
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-cache, no-transform"),
    );
    response
        .headers_mut()
        .insert("x-accel-buffering", HeaderValue::from_static("no"));
    response
}

pub(crate) async fn reset(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    state.store.clear(&id).await?;
    if id == DESKTOP_CONVERSATION_ID {
        state.ensure_default_session().await?;
    }
    state.bus.emit_changed(&id);
    Ok(Json(json!({ "status": "reset" })))
}

async fn older_cursor_for(
    state: &AppState,
    id: &str,
    first_seq: Option<i64>,
) -> Result<Option<String>> {
    let Some(seq) = first_seq else {
        return Ok(None);
    };
    let has_older = !state
        .store
        .load_full_history(id, Some(seq), 1)
        .await?
        .is_empty();
    Ok(has_older.then(|| seq.to_string()))
}

fn session_summary_json(meta: SessionMeta) -> Value {
    json!({
        "id": meta.id,
        "title": if meta.title.is_empty() { Value::Null } else { json!(meta.title) },
        "ownerId": LOCAL_CONVERSATION_OWNER_ID,
        "source": "desktop",
        "kind": "user",
        "createdAt": meta.created_at.to_rfc3339(),
        "updatedAt": meta.updated_at.to_rfc3339(),
        "parentId": null,
    })
}

fn display_message_json(stored: StoredMessage) -> Value {
    let created = stored.message.created_at.to_rfc3339();
    json!({
        "message": stored.message,
        "order": {
            "createdAtText": created,
            "stream": 0,
            "position": stored.seq.to_string(),
        }
    })
}
