//! Operator-only routes for reviewing outside chats (docs/features/channels.md).

use axum::{
    extract::{Path, Query, State},
    Json,
};
use serde::Deserialize;

use rushdino_common::Result;

use crate::{
    channels::{
        channel_activity, channel_operator_ids, channel_people, channel_work, get_channel,
        list_channel_messages, list_channels, update_channel, ChannelActivityItem,
        ChannelMessageView, ChannelPersonView, ChannelUpdate, ChannelView, ChannelWorkItem,
        PendingQuestion,
    },
    routes::common::LimitQuery,
    state::AppState,
};

/// GET /api/channels — every channel, pending ones first.
pub async fn list(State(state): State<AppState>) -> Result<Json<Vec<ChannelView>>> {
    Ok(Json(
        list_channels(state.pool().as_ref(), &state.channel_platforms).await?,
    ))
}

/// GET /api/channels/:id — one channel with its seats.
pub async fn get(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<ChannelView>> {
    Ok(Json(
        get_channel(state.pool().as_ref(), &state.channel_platforms, &id).await?,
    ))
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateChannelRequest {
    pub state: Option<String>,
    pub notes: Option<String>,
    /// `restricted` or `full`: what the bots may use in this chat's turns.
    pub tools: Option<String>,
}

/// PATCH /api/channels/:id — set a channel's state, notes or tools.
pub async fn update(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(body): Json<UpdateChannelRequest>,
) -> Result<Json<ChannelView>> {
    let view = update_channel(
        state.pool().as_ref(),
        &state.channel_platforms,
        &id,
        ChannelUpdate {
            state: body.state,
            notes: body.notes,
            tools: body.tools,
        },
    )
    .await?;
    state.runtime.notify_channel_outbox();
    Ok(Json(view))
}

/// GET /api/channels/:id/activity — what the bots did in the chat, newest first.
pub async fn activity(
    Path(id): Path<String>,
    Query(query): Query<LimitQuery>,
    State(state): State<AppState>,
) -> Result<Json<Vec<ChannelActivityItem>>> {
    Ok(Json(
        channel_activity(state.pool().as_ref(), &id, query.limit.unwrap_or(50)).await?,
    ))
}

/// GET /api/channels/:id/tasks — what needs the operator from the chat, then tasks started there.
pub async fn tasks(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Vec<ChannelWorkItem>>> {
    let questions: Vec<PendingQuestion> = state
        .input_gate
        .list_pending()
        .into_iter()
        .map(|request| PendingQuestion {
            request_id: request.request_id,
            conversation_id: request.conversation_id,
            title: request.payload.spec.title,
            created_at: request.created_at,
        })
        .collect();
    Ok(Json(
        channel_work(state.pool().as_ref(), &id, &questions, chrono::Utc::now()).await?,
    ))
}

/// GET /api/channels/:id/people — the operator, then everyone who wrote in the chat.
pub async fn people(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Vec<ChannelPersonView>>> {
    let pool = state.pool();
    let operators =
        channel_operator_ids(pool.as_ref(), Some(&state.channel_platforms), &id).await?;
    Ok(Json(channel_people(pool.as_ref(), &id, &operators).await?))
}

/// GET /api/channels/:id/messages — the newest messages in and out, oldest first; a pending
/// chat's held messages are its `held` incoming rows.
pub async fn messages(
    Path(id): Path<String>,
    Query(query): Query<LimitQuery>,
    State(state): State<AppState>,
) -> Result<Json<Vec<ChannelMessageView>>> {
    Ok(Json(
        list_channel_messages(
            state.pool().as_ref(),
            &state.channel_platforms,
            &id,
            query.limit.unwrap_or(100),
        )
        .await?,
    ))
}
