//! `channel_send`: a bot posts into an outside chat where it holds a seat
//! (docs/features/channels.md#speaking-out).

use std::sync::Arc;

use async_trait::async_trait;
use chrono::Utc;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use rushdino_common::{AppError, Result};

use crate::{
    caller::Turn, channel_turn::channel_of_context,
    runtime_context::current_tool_execution_context, tool_registry::Tool,
};

const MAX_TEXT_CHARS: usize = 20_000;

pub struct ChannelSendTool {
    pool: Arc<SqlitePool>,
}

impl ChannelSendTool {
    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self { pool }
    }

    async fn list(&self, bot_id: &str, only: Option<&str>) -> Result<String> {
        let rows = sqlx::query(
            "SELECT c.id, c.platform, c.kind, c.title, c.state, s.role \
             FROM channel_seats s JOIN channels c ON c.id = s.channel_id \
             WHERE s.bot_id = ?1 AND (?2 IS NULL OR c.id = ?2) \
             ORDER BY c.updated_at DESC LIMIT 100",
        )
        .bind(bot_id)
        .bind(only)
        .fetch_all(self.pool.as_ref())
        .await?;
        let channels: Vec<Value> = rows
            .into_iter()
            .map(|row| {
                json!({
                    "channelId": row.get::<String, _>("id"),
                    "platform": row.get::<String, _>("platform"),
                    "kind": row.get::<String, _>("kind"),
                    "title": row.get::<String, _>("title"),
                    "state": row.get::<String, _>("state"),
                    "seat": row.get::<String, _>("role"),
                })
            })
            .collect();
        Ok(json!({ "channels": channels }).to_string())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    #[serde(default)]
    channel_id: Option<String>,
    #[serde(default)]
    text: Option<String>,
}

#[async_trait]
impl Tool for ChannelSendTool {
    fn name(&self) -> &str {
        "channel_send"
    }

    fn description(&self) -> &str {
        "Post a message into an outside channel (a Telegram group, topic or DM) where you hold a \
         lead or member seat, with your own account. Call with no arguments to list your channels. \
         A turn that came from a channel may post only into that same channel; your final answer \
         there is already posted, so use this only for a separate message."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "channel_id": { "type": "string", "description": "The channel to post into; omit to list your channels." },
                "text": { "type": "string", "minLength": 1, "maxLength": MAX_TEXT_CHARS }
            }
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let args: Args =
            serde_json::from_value(args).map_err(|e| AppError::Validation(e.to_string()))?;
        let context = current_tool_execution_context()
            .ok_or_else(|| AppError::Agent("channel_send requires an active bot turn".into()))?;
        if context.turn == Turn::Background {
            return Err(AppError::Validation(
                "a background session cannot post into channels".into(),
            ));
        }
        let bot_id = context.actor_id.trim().to_owned();
        if bot_id.is_empty() || bot_id.contains(':') {
            return Err(AppError::Validation(
                "channel_send requires a bot caller".into(),
            ));
        }
        let from_channel = channel_of_context(&context);
        let Some(channel_id) = args
            .channel_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
        else {
            return self.list(&bot_id, from_channel.as_deref()).await;
        };
        if from_channel.as_deref().is_some_and(|own| own != channel_id) {
            return Err(AppError::Validation(
                "a turn from an outside channel can post only into that same channel".into(),
            ));
        }
        let text = args.text.as_deref().map(str::trim).unwrap_or_default();
        if text.is_empty() || text.chars().count() > MAX_TEXT_CHARS {
            return Err(AppError::Validation(format!(
                "text must contain 1 to {MAX_TEXT_CHARS} characters"
            )));
        }
        let seat: Option<(String, String)> = sqlx::query_as(
            "SELECT s.role, c.state FROM channel_seats s JOIN channels c ON c.id = s.channel_id \
             WHERE s.channel_id = ?1 AND s.bot_id = ?2",
        )
        .bind(channel_id)
        .bind(&bot_id)
        .fetch_optional(self.pool.as_ref())
        .await?;
        let Some((role, state)) = seat else {
            return Err(AppError::Validation(format!(
                "you hold no seat in channel {channel_id}"
            )));
        };
        if role == "observer" {
            return Err(AppError::Validation(
                "an observer seat only reads; it cannot post".into(),
            ));
        }
        if state != "active" {
            return Err(AppError::Validation(format!(
                "channel {channel_id} is {state}; only an active channel takes messages"
            )));
        }
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT INTO channel_messages \
             (id, channel_id, direction, bot_id, text, state, source_ref, created_at, updated_at) \
             VALUES (?1, ?2, 'out', ?3, ?4, 'pending', ?5, ?6, ?6)",
        )
        .bind(&id)
        .bind(channel_id)
        .bind(&bot_id)
        .bind(text)
        .bind(format!("tool:{id}"))
        .bind(&now)
        .execute(self.pool.as_ref())
        .await?;
        Ok(json!({ "queued": true, "channelId": channel_id, "messageId": id }).to_string())
    }
}

#[cfg(test)]
#[path = "channel_send_tests.rs"]
mod tests;
