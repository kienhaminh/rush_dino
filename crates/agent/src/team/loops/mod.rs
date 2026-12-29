//! Recurring agent loops: schedule definitions, due dispatch into `AgentMessageStore`,
//! and `auto_pause`-aware execution.

mod bot_access;
mod dispatch;
mod execution;
mod schedule;
mod store;

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

use rushdino_common::Result;

pub(crate) use bot_access::{BotRoutines, NewRoutine};
pub(crate) use dispatch::routine_input;
pub(crate) use execution::prepare_routine_execution;
pub use schedule::is_quiet_reply;
#[cfg(test)]
use schedule::CronSchedule;

pub const SCHEDULE_KIND_RECURRING: &str = "recurring";
pub const SCHEDULE_KIND_ONCE: &str = "once";
pub const DELIVERY_MODE_NEW_THREAD: &str = "new_thread";
pub const DELIVERY_MODE_SAME_THREAD: &str = "same_thread";

/// A quiet routine keeps all provisional work rooted in its private execution conversation.
pub(crate) fn is_provisional_context(ctx: &crate::runtime_context::ToolExecutionContext) -> bool {
    ctx.root_chat
        .as_ref()
        .is_some_and(|root| root.conversation_id.starts_with("routine:"))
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
    #[serde(default = "default_schedule_kind")]
    pub schedule_kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_at: Option<String>,
    #[serde(default = "default_delivery_mode")]
    pub delivery_mode: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skill_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub playbook_settings: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_loop_id: Option<String>,
    #[serde(default)]
    pub rearm_count: i64,
    #[serde(default)]
    pub max_rearms: i64,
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

fn default_schedule_kind() -> String {
    SCHEDULE_KIND_RECURRING.to_owned()
}

fn default_delivery_mode() -> String {
    DELIVERY_MODE_NEW_THREAD.to_owned()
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

/// Deserializes a tri-state patch field (`None` = omitted, `Some(None)` = explicit `null`, `Some(Some(T))` = value).
pub(crate) fn deserialize_double_option<'de, T, D>(
    deserializer: D,
) -> std::result::Result<Option<Option<T>>, D::Error>
where
    T: serde::Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    <Option<T> as serde::Deserialize>::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, Default, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateAgentLoopBody {
    pub agent_id: String,
    pub name: String,
    #[serde(default)]
    pub prompt: String,
    pub schedule_kind: Option<String>,
    pub run_at: Option<String>,
    pub after_seconds: Option<i64>,
    pub delivery_mode: Option<String>,
    pub skill_name: Option<String>,
    pub playbook_settings: Option<serde_json::Value>,
    pub parent_loop_id: Option<String>,
    pub max_rearms: Option<i64>,
    pub interval_secs: Option<i64>,
    pub cron_expr: Option<String>,
    pub enabled: Option<bool>,
    pub model_tier: Option<String>,
    pub timezone: Option<String>,
    pub quiet_if_empty: Option<bool>,
}

#[derive(Debug, Clone, Default, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateAgentLoopBody {
    pub name: Option<String>,
    pub prompt: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub run_at: Option<Option<String>>,
    pub delivery_mode: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub skill_name: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub playbook_settings: Option<Option<serde_json::Value>>,
    pub max_rearms: Option<i64>,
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

// The concrete names appear in HTTP schemas and Serde errors. Keep the agent API names.
pub use CreateAgentLoopBody as CreateAgentLoopInput;
pub use UpdateAgentLoopBody as UpdateAgentLoopInput;

pub struct AgentLoopStore {
    pub(super) pool: Arc<SqlitePool>,
    pub(super) safety: Option<Arc<crate::safety::Safety>>,
}

impl AgentLoopStore {
    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self { pool, safety: None }
    }

    pub fn with_safety(mut self, safety: Arc<crate::safety::Safety>) -> Self {
        self.safety = Some(safety);
        self
    }

    pub(super) fn max_enabled_routines(&self) -> i64 {
        self.safety
            .as_ref()
            .map(|s| s.limits().max_active_routines as i64)
            .unwrap_or(schedule::MAX_ENABLED_ROUTINES)
    }

    pub(super) fn max_active_one_shots(&self) -> i64 {
        self.safety
            .as_ref()
            .map(|s| s.limits().max_active_one_shots as i64)
            .unwrap_or(schedule::MAX_ACTIVE_ONE_SHOTS)
    }

    pub(super) fn map_row(row: sqlx::sqlite::SqliteRow) -> Result<AgentLoop> {
        let playbook_settings_json: Option<String> =
            row.try_get("playbook_settings_json").unwrap_or(None);
        let playbook_settings = playbook_settings_json
            .as_deref()
            .filter(|raw| !raw.trim().is_empty())
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok());
        Ok(AgentLoop {
            id: row.try_get("id")?,
            agent_id: row.try_get("agent_id")?,
            name: row.try_get("name")?,
            prompt: row.try_get("prompt")?,
            schedule_kind: row
                .try_get::<String, _>("schedule_kind")
                .unwrap_or_else(|_| SCHEDULE_KIND_RECURRING.to_owned()),
            run_at: row.try_get("run_at").unwrap_or(None),
            delivery_mode: row
                .try_get::<String, _>("delivery_mode")
                .unwrap_or_else(|_| DELIVERY_MODE_NEW_THREAD.to_owned()),
            skill_name: row.try_get("skill_name").unwrap_or(None),
            playbook_settings,
            parent_loop_id: row.try_get("parent_loop_id").unwrap_or(None),
            rearm_count: row.try_get::<i64, _>("rearm_count").unwrap_or(0),
            max_rearms: row.try_get::<i64, _>("max_rearms").unwrap_or(0),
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
