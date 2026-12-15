//! Recurring agent loops: schedule definitions, due dispatch into `AgentMessageStore`,
//! and `auto_pause`-aware execution.

mod bot_access;
mod dispatch;
mod schedule;
mod store;

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

use rushdino_common::Result;

pub(crate) use bot_access::{BotRoutines, NewRoutine};
pub(crate) use dispatch::routine_input;
#[allow(unused_imports)]
pub use schedule::{is_quiet_reply, CronSchedule};

/// A quiet routine keeps all provisional work rooted in its private execution conversation.
pub(crate) fn is_provisional_context(ctx: &crate::runtime_context::ToolExecutionContext) -> bool {
    ctx.root_chat
        .as_ref()
        .is_some_and(|root| root.conversation_id.starts_with("routine:"))
}

pub(crate) async fn quiet_for_message(pool: &SqlitePool, message_id: &str) -> Result<bool> {
    Ok(sqlx::query_scalar::<_, i64>("SELECT COALESCE((SELECT l.quiet_if_empty FROM agent_messages m JOIN agent_loops l ON l.id=m.loop_id WHERE m.id=?),1)")
        .bind(message_id).fetch_one(pool).await? != 0)
}

#[cfg(test)]
use crate::{
    agent_manager::AgentManager,
    agent_message_store::{AgentMessageState, AgentMessageStore},
    safety::{AutoPause, ItemKind},
};
#[cfg(test)]
use chrono::{DateTime, Duration};
#[cfg(test)]
use rushdino_common::AppError;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AgentLoop {
    pub id: String,
    pub agent_id: String,
    pub name: String,
    pub prompt: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interval_secs: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cron_expr: Option<String>,
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_tier: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    pub quiet_if_empty: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin_chat_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_run_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_run_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_message_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AgentLoopRun {
    pub id: String,
    pub loop_id: String,
    pub agent_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    /// Runtime execution associated with this receipt, if one was started.
    #[serde(default)]
    pub run_id: Option<String>,
    /// Recorded root trace for the receipt, if tracing persisted one.
    #[serde(default)]
    pub trace_id: Option<String>,
    /// Provider-reported token usage for the execution, when available.
    #[serde(default)]
    pub usage: Option<AgentLoopUsage>,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub started_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AgentLoopUsage {
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub total_tokens: i64,
}

fn deserialize_double_option<'de, T, D>(
    deserializer: D,
) -> std::result::Result<Option<Option<T>>, D::Error>
where
    T: serde::Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    <Option<T> as serde::Deserialize>::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateAgentLoopInput {
    pub agent_id: String,
    pub name: String,
    pub prompt: String,
    pub interval_secs: Option<i64>,
    pub cron_expr: Option<String>,
    pub enabled: Option<bool>,
    pub model_tier: Option<String>,
    pub timezone: Option<String>,
    pub quiet_if_empty: Option<bool>,
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateAgentLoopInput {
    pub name: Option<String>,
    pub prompt: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub interval_secs: Option<Option<i64>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub cron_expr: Option<Option<String>>,
    pub enabled: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub model_tier: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub timezone: Option<Option<String>>,
    pub quiet_if_empty: Option<bool>,
}

pub struct AgentLoopStore {
    pub(super) pool: Arc<SqlitePool>,
}

impl AgentLoopStore {
    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self { pool }
    }

    pub(super) fn map_row(row: sqlx::sqlite::SqliteRow) -> Result<AgentLoop> {
        Ok(AgentLoop {
            id: row.try_get("id")?,
            agent_id: row.try_get("agent_id")?,
            name: row.try_get("name")?,
            prompt: row.try_get("prompt")?,
            interval_secs: row.try_get("interval_secs")?,
            cron_expr: row.try_get("cron_expr")?,
            enabled: row.try_get::<i64, _>("enabled")? != 0,
            model_tier: row.try_get("model_tier")?,
            timezone: row.try_get("timezone").unwrap_or(None),
            quiet_if_empty: row.try_get::<i64, _>("quiet_if_empty").unwrap_or(0) != 0,
            origin_chat_id: row.try_get("origin_chat_id")?,
            next_run_at: row.try_get("next_run_at")?,
            last_run_at: row.try_get("last_run_at")?,
            last_message_id: row.try_get("last_message_id")?,
            last_status: row.try_get("last_status")?,
            last_error: row.try_get("last_error")?,
            created_at: row.try_get("created_at")?,
            updated_at: row.try_get("updated_at")?,
        })
    }
}

#[cfg(test)]
#[path = "agent_loops_tests.rs"]
mod tests;
