//! Settings › Background: live runtime status, dynamic concurrency limits, quiet hours &
//! attention guard policy, heartbeat watchdog controls, unified long-horizon goals (from
//! `/api/agent-loops`), and Board assignment follow-ups (from `/api/heartbeat/goals`).

use std::collections::BTreeSet;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::views::chat::routines::model::RoutineLoop;

use super::super::components::DotTone;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeartbeatSettingsEntry {
    pub enabled: bool,
    pub self_heal_enabled: bool,
    pub reconcile_interval_secs: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveBackgroundRunEntry {
    pub id: String,
    pub title: String,
    pub state: String,
    pub source: String,
    #[serde(default)]
    pub parent_session_id: Option<String>,
    #[serde(default)]
    pub started_at: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProactiveDeliveryEntry {
    pub id: String,
    pub source_kind: String,
    pub bot_id: String,
    pub state: String,
    pub created_at: String,
    #[serde(default)]
    pub delivered_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundStatusEntry {
    pub inbox_workers_active: usize,
    pub inbox_workers_limit: usize,
    pub follow_ups_active: usize,
    pub follow_ups_limit: usize,
    #[serde(default)]
    pub subagents_active: usize,
    #[serde(default)]
    pub subagents_limit: usize,
    #[serde(default)]
    pub active_runs: Vec<ActiveBackgroundRunEntry>,
    pub deferred_count: i64,
    pub suppressed_24h_count: i64,
    #[serde(default)]
    pub recent_deliveries: Vec<ProactiveDeliveryEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimePolicyConfig {
    pub max_concurrent_inbox_workers: usize,
    pub max_concurrent_follow_ups: usize,
    pub max_concurrent_subagents: usize,
    pub max_active_routines: usize,
    pub max_active_one_shots: usize,
    pub quiet_hours_start: Option<String>,
    pub quiet_hours_end: Option<String>,
    pub timezone: Option<String>,
    pub max_proactive_per_hour: u32,
    pub dedup_window_secs: u64,
    pub batch_digest_during_quiet_hours: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardFollowUpEntry {
    pub id: String,
    pub chat_id: String,
    pub task_id: String,
    #[serde(default)]
    pub task_title: Option<String>,
    pub request: String,
    pub mode: String,
    pub condition: String,
    pub wake_at: String,
    pub status: String,
    #[serde(default)]
    pub blocker: Option<String>,
}

impl BoardFollowUpEntry {
    pub fn display_title(&self) -> String {
        if let Some(title) = self
            .task_title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return title.to_owned();
        }
        let req = self.request.trim();
        if !req.is_empty() {
            let mut chars = req.chars();
            let short: String = chars.by_ref().take(60).collect();
            return if chars.next().is_some() {
                format!("{short}…")
            } else {
                short
            };
        }
        "Board follow-up".to_owned()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmDeleteTarget {
    GoalLoop(String),
    FollowUp(String),
}

#[derive(Default)]
pub struct BackgroundState {
    pub status: Option<Result<BackgroundStatusEntry, String>>,
    pub policy: Option<Result<RuntimePolicyConfig, String>>,
    pub settings: Option<Result<HeartbeatSettingsEntry, String>>,
    pub goal_loops: Option<Result<Vec<RoutineLoop>, String>>,
    pub follow_ups: Option<Result<Vec<BoardFollowUpEntry>, String>>,
    pub loading: bool,
    pub busy: bool,
    pub feedback: Option<(String, bool)>,
    pub expanded: BTreeSet<String>,
    pub confirm_delete: Option<ConfirmDeleteTarget>,
}

pub fn parse_settings(value: &Value) -> Result<HeartbeatSettingsEntry, String> {
    serde_json::from_value(value.clone())
        .map_err(|_| "The server sent unexpected heartbeat settings.".to_owned())
}

pub fn parse_status(value: &Value) -> Result<BackgroundStatusEntry, String> {
    serde_json::from_value(value.clone())
        .map_err(|_| "The server sent unexpected background status.".to_owned())
}

pub fn parse_runtime_policy(value: &Value) -> Result<RuntimePolicyConfig, String> {
    let limits = value.get("limits").unwrap_or(&Value::Null);
    let notifications = value.get("notifications").unwrap_or(&Value::Null);
    let opt_str = |obj: &Value, key: &str| {
        obj.get(key)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    Ok(RuntimePolicyConfig {
        max_concurrent_inbox_workers: limits
            .get("max_concurrent_inbox_workers")
            .and_then(Value::as_u64)
            .unwrap_or(4) as usize,
        max_concurrent_follow_ups: limits
            .get("max_concurrent_follow_ups")
            .and_then(Value::as_u64)
            .unwrap_or(2) as usize,
        max_concurrent_subagents: limits
            .get("max_concurrent_subagents")
            .and_then(Value::as_u64)
            .unwrap_or(4) as usize,
        max_active_routines: limits
            .get("max_active_routines")
            .and_then(Value::as_u64)
            .unwrap_or(20) as usize,
        max_active_one_shots: limits
            .get("max_active_one_shots")
            .and_then(Value::as_u64)
            .unwrap_or(10) as usize,
        quiet_hours_start: opt_str(notifications, "quiet_hours_start"),
        quiet_hours_end: opt_str(notifications, "quiet_hours_end"),
        timezone: opt_str(notifications, "timezone"),
        max_proactive_per_hour: notifications
            .get("max_proactive_per_hour")
            .and_then(Value::as_u64)
            .unwrap_or(6) as u32,
        dedup_window_secs: notifications
            .get("dedup_window_secs")
            .and_then(Value::as_u64)
            .unwrap_or(3600),
        batch_digest_during_quiet_hours: notifications
            .get("batch_digest_during_quiet_hours")
            .and_then(Value::as_bool)
            .unwrap_or(true),
    })
}

pub fn parse_goal_loops(value: &Value) -> Result<Vec<RoutineLoop>, String> {
    let items: Vec<RoutineLoop> = value
        .get("items")
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok())
        .ok_or_else(|| "The server sent an unexpected routines list.".to_owned())?;
    Ok(items.into_iter().filter(|l| l.goal.is_some()).collect())
}

pub fn parse_follow_ups(value: &Value) -> Result<Vec<BoardFollowUpEntry>, String> {
    value
        .get("goals")
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok())
        .ok_or_else(|| "The server sent an unexpected follow-ups list.".to_owned())
}

pub fn status_tone(status: &str) -> DotTone {
    match status {
        "active" | "running" => DotTone::Ok,
        "waiting_input" | "blocked" | "expired" | "queued" => DotTone::Attention,
        _ => DotTone::Idle,
    }
}

pub fn status_label(status: &str) -> &'static str {
    match status {
        "active" => "Active",
        "running" => "Running",
        "queued" => "Queued",
        "paused" => "Paused",
        "waiting_input" => "Needs input",
        "blocked" => "Blocked",
        "expired" => "Expired",
        "completed" => "Completed",
        "cancelled" => "Cancelled",
        "abandoned" => "Abandoned",
        _ => "Unknown",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum QuietHoursPreset {
    Off,
    Late10To7,
    Late10To8,
    Late11To7,
    Custom,
}

impl QuietHoursPreset {
    pub(super) fn from_pair(start: Option<&str>, end: Option<&str>) -> Self {
        match (start, end) {
            (None, None) => Self::Off,
            (Some("22:00"), Some("07:00")) => Self::Late10To7,
            (Some("22:00"), Some("08:00")) => Self::Late10To8,
            (Some("23:00"), Some("07:00")) => Self::Late11To7,
            _ => Self::Custom,
        }
    }

    pub(super) fn patch_with_timezone(self, current_timezone: Option<&str>) -> Value {
        let tz = current_timezone
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("local");
        match self {
            Self::Off | Self::Custom => json!({
                "notifications": {
                    "quiet_hours_start": null,
                    "quiet_hours_end": null
                }
            }),
            Self::Late10To7 => json!({
                "notifications": {
                    "quiet_hours_start": "22:00",
                    "quiet_hours_end": "07:00",
                    "timezone": tz
                }
            }),
            Self::Late10To8 => json!({
                "notifications": {
                    "quiet_hours_start": "22:00",
                    "quiet_hours_end": "08:00",
                    "timezone": tz
                }
            }),
            Self::Late11To7 => json!({
                "notifications": {
                    "quiet_hours_start": "23:00",
                    "quiet_hours_end": "07:00",
                    "timezone": tz
                }
            }),
        }
    }
}

pub(super) const RECONCILE_INTERVAL_OPTIONS: [(i64, &str); 4] = [
    (300, "5 min"),
    (900, "15 min"),
    (1800, "30 min"),
    (3600, "1 h"),
];
pub(super) const INBOX_WORKER_OPTIONS: [(usize, &str); 4] =
    [(2, "2"), (4, "4"), (8, "8"), (12, "12")];
pub(super) const FOLLOW_UP_WORKER_OPTIONS: [(usize, &str); 4] =
    [(1, "1"), (2, "2"), (4, "4"), (6, "6")];
pub(super) const SUBAGENT_WORKER_OPTIONS: [(usize, &str); 4] =
    [(2, "2"), (4, "4"), (8, "8"), (16, "16")];
pub(super) const ROUTINE_CAP_OPTIONS: [(usize, &str); 4] =
    [(10, "10"), (20, "20"), (50, "50"), (100, "100")];
pub(super) const ONE_SHOT_CAP_OPTIONS: [(usize, &str); 4] =
    [(5, "5"), (10, "10"), (25, "25"), (50, "50")];
pub(super) const QUIET_PRESET_OPTIONS: [(QuietHoursPreset, &str); 4] = [
    (QuietHoursPreset::Off, "Off"),
    (QuietHoursPreset::Late10To7, "22:00–07:00"),
    (QuietHoursPreset::Late10To8, "22:00–08:00"),
    (QuietHoursPreset::Late11To7, "23:00–07:00"),
];
pub(super) const HOURLY_CAP_OPTIONS: [(u32, &str); 4] =
    [(3, "3"), (6, "6"), (12, "12"), (24, "24")];
pub(super) const DEDUP_WINDOW_OPTIONS: [(u64, &str); 4] = [
    (900, "15 min"),
    (3600, "1 h"),
    (21_600, "6 h"),
    (86_400, "24 h"),
];
