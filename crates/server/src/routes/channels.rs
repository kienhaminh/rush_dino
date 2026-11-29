//! Operator-only routes for reviewing outside chats (docs/features/channels.md).

use axum::{
    extract::{Path, Query, State},
    Json,
};
use serde::Deserialize;

use rushdino_common::Result;

use crate::{
    channels::{
        get_channel, list_channel_messages, list_channels, set_participant_role, set_seat_role,
        update_channel, ChannelMessageView, ChannelUpdate, ChannelView, ParticipantView,
    },
    state::AppState,
};

/// GET /api/channels — every channel, pending ones first.
pub async fn list(State(state): State<AppState>) -> Result<Json<Vec<ChannelView>>> {
    Ok(Json(list_channels(state.pool().as_ref()).await?))
}

/// GET /api/channels/:id — one channel with its seats.
pub async fn get(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<ChannelView>> {
    Ok(Json(get_channel(state.pool().as_ref(), &id).await?))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateChannelRequest {
    pub state: Option<String>,
    pub notes: Option<String>,
}

/// PATCH /api/channels/:id — set a channel's state or notes.
pub async fn update(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(body): Json<UpdateChannelRequest>,
) -> Result<Json<ChannelView>> {
    Ok(Json(
        update_channel(
            state.pool().as_ref(),
            &id,
            ChannelUpdate {
                state: body.state,
                notes: body.notes,
            },
        )
        .await?,
    ))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RoleRequest {
    pub role: String,
}

/// PUT /api/channels/:id/seats/:bot — set a seated bot's role.
pub async fn put_seat(
    Path((id, bot)): Path<(String, String)>,
    State(state): State<AppState>,
    Json(body): Json<RoleRequest>,
) -> Result<Json<ChannelView>> {
    Ok(Json(
        set_seat_role(state.pool().as_ref(), &id, &bot, body.role.trim()).await?,
    ))
}

#[derive(Debug, Deserialize)]
pub struct MessagesQuery {
    pub limit: Option<i64>,
}

/// GET /api/channels/:id/messages — the newest messages in and out, oldest first.
pub async fn messages(
    Path(id): Path<String>,
    Query(query): Query<MessagesQuery>,
    State(state): State<AppState>,
) -> Result<Json<Vec<ChannelMessageView>>> {
    Ok(Json(
        list_channel_messages(state.pool().as_ref(), &id, query.limit.unwrap_or(100)).await?,
    ))
}

/// PUT /api/channel-participants/:platform/:user — set a person's role on a platform.
pub async fn put_participant(
    Path((platform, user)): Path<(String, String)>,
    State(state): State<AppState>,
    Json(body): Json<RoleRequest>,
) -> Result<Json<ParticipantView>> {
    Ok(Json(
        set_participant_role(state.pool().as_ref(), &platform, &user, body.role.trim()).await?,
    ))
}
