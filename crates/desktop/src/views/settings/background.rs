//! Settings › Background: live runtime status, dynamic concurrency limits, quiet hours &
//! attention guard policy, heartbeat watchdog controls, unified long-horizon goals (from
//! `/api/agent-loops`), and Board assignment follow-ups (from `/api/heartbeat/goals`).

use std::collections::BTreeSet;

use gpui::{
    AnyElement, Context, IntoElement, ParentElement, StatefulInteractiveElement as _, Styled, div,
    px,
};
use gpui_component::{Disableable as _, Sizable as _, h_flex, switch::Switch, v_flex};
use gpui_kit_assets::IconName as KitIcon;
use reqwest::Method;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::client::ApiClient;
use crate::theme::TypeScale as _;
use crate::theme::{
    RushTheme, TYPE_MICRO, TagTone, action_icon, disclosure_row, loading_line, secondary_button,
    segmented, tag,
};
use crate::views::chat::routines::model::{RoutineLoop, list_after_read};

use super::components::{
    DotTone, GROUP_GAP, inline_feedback, page_header, settings_group, settings_row, status_line,
};
use super::{SettingsView, count_noun};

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

fn keep_loaded<T>(
    previous: Option<Result<T, String>>,
    read: Result<T, String>,
) -> Option<Result<T, String>> {
    match (previous, read) {
        (_, Ok(value)) => Some(Ok(value)),
        (Some(Ok(value)), Err(_)) => Some(Ok(value)),
        (_, Err(err)) => Some(Err(err)),
    }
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
enum QuietHoursPreset {
    Off,
    Late10To7,
    Late10To8,
    Late11To7,
    Custom,
}

impl QuietHoursPreset {
    fn from_pair(start: Option<&str>, end: Option<&str>) -> Self {
        match (start, end) {
            (None, None) => Self::Off,
            (Some("22:00"), Some("07:00")) => Self::Late10To7,
            (Some("22:00"), Some("08:00")) => Self::Late10To8,
            (Some("23:00"), Some("07:00")) => Self::Late11To7,
            _ => Self::Custom,
        }
    }

    fn patch_with_timezone(self, current_timezone: Option<&str>) -> Value {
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

const RECONCILE_INTERVAL_OPTIONS: [(i64, &str); 4] = [
    (300, "5 min"),
    (900, "15 min"),
    (1800, "30 min"),
    (3600, "1 h"),
];
const INBOX_WORKER_OPTIONS: [(usize, &str); 4] = [(2, "2"), (4, "4"), (8, "8"), (12, "12")];
const FOLLOW_UP_WORKER_OPTIONS: [(usize, &str); 4] = [(1, "1"), (2, "2"), (4, "4"), (6, "6")];
const SUBAGENT_WORKER_OPTIONS: [(usize, &str); 4] = [(2, "2"), (4, "4"), (8, "8"), (16, "16")];
const ROUTINE_CAP_OPTIONS: [(usize, &str); 4] = [(10, "10"), (20, "20"), (50, "50"), (100, "100")];
const ONE_SHOT_CAP_OPTIONS: [(usize, &str); 4] = [(5, "5"), (10, "10"), (25, "25"), (50, "50")];
const QUIET_PRESET_OPTIONS: [(QuietHoursPreset, &str); 4] = [
    (QuietHoursPreset::Off, "Off"),
    (QuietHoursPreset::Late10To7, "22:00–07:00"),
    (QuietHoursPreset::Late10To8, "22:00–08:00"),
    (QuietHoursPreset::Late11To7, "23:00–07:00"),
];
const HOURLY_CAP_OPTIONS: [(u32, &str); 4] = [(3, "3"), (6, "6"), (12, "12"), (24, "24")];
const DEDUP_WINDOW_OPTIONS: [(u64, &str); 4] = [
    (900, "15 min"),
    (3600, "1 h"),
    (21_600, "6 h"),
    (86_400, "24 h"),
];

impl SettingsView {
    pub(crate) fn refresh_background(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        if self.background.loading {
            return;
        }
        self.background.loading = true;
        self.spawn_api(
            cx,
            async move {
                tokio::join!(
                    api.get_json("/api/background/status"),
                    api.get_json("/api/config"),
                    api.get_json("/api/heartbeat/settings"),
                    api.get_json("/api/agent-loops"),
                    api.get_json("/api/heartbeat/goals")
                )
            },
            |view, (status, config, settings, loops, follow_ups), cx| {
                view.background.loading = false;
                let next_status = status
                    .map_err(|err| err.message)
                    .and_then(|value| parse_status(&value));
                if let Ok(ref s) = next_status {
                    let count = s.active_runs.len();
                    view.app_state.update(cx, |state, cx| {
                        if state.active_background_runs != count {
                            state.active_background_runs = count;
                            cx.notify();
                        }
                    });
                }
                let next_policy = config
                    .map_err(|err| err.message)
                    .and_then(|value| parse_runtime_policy(&value));
                let next_settings = settings
                    .map_err(|err| err.message)
                    .and_then(|value| parse_settings(&value));
                let next_loops = loops
                    .map_err(|err| err.message)
                    .and_then(|value| parse_goal_loops(&value));
                let next_follow_ups = follow_ups
                    .map_err(|err| err.message)
                    .and_then(|value| parse_follow_ups(&value));

                view.background.status = keep_loaded(view.background.status.take(), next_status);
                view.background.policy = keep_loaded(view.background.policy.take(), next_policy);
                view.background.settings =
                    keep_loaded(view.background.settings.take(), next_settings);
                view.background.goal_loops =
                    list_after_read(view.background.goal_loops.take(), next_loops);
                view.background.follow_ups =
                    list_after_read(view.background.follow_ups.take(), next_follow_ups);
            },
        );
    }

    pub(super) fn patch_runtime_config(&mut self, payload: Value, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        if self.background.busy {
            return;
        }
        self.background.busy = true;
        self.background.feedback = None;
        self.spawn_api(
            cx,
            async move {
                api.send_json::<Value>(Method::PATCH, "/api/config", Some(&payload))
                    .await
            },
            |view, result, cx| {
                view.background.busy = false;
                match result {
                    Ok(value) => {
                        let parsed = parse_runtime_policy(&value);
                        view.background.policy = keep_loaded(view.background.policy.take(), parsed);
                        view.background.feedback =
                            Some(("Background policy saved.".to_owned(), false));
                    }
                    Err(err) => {
                        view.background.feedback = Some((err.message, true));
                    }
                }
                view.hide_note_later(|v| Some(&mut v.background.feedback), cx);
                view.refresh_background(cx);
            },
        );
    }

    pub(super) fn abort_background_run(&mut self, run_id: String, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        if self.background.busy {
            return;
        }
        self.background.busy = true;
        self.background.feedback = None;
        let path = format!("/api/runs/{}/abort", ApiClient::path_segment(&run_id));
        self.spawn_api(
            cx,
            async move {
                api.send_json::<Value>(Method::POST, &path, None::<&Value>)
                    .await
            },
            |view, result, cx| {
                view.background.busy = false;
                view.background.feedback = Some(match result {
                    Ok(_) => ("Stop requested for running task.".to_owned(), false),
                    Err(err) => (err.message, true),
                });
                view.hide_note_later(|v| Some(&mut v.background.feedback), cx);
                view.refresh_background(cx);
            },
        );
    }

    pub(super) fn flush_deferred_deliveries(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        if self.background.busy {
            return;
        }
        self.background.busy = true;
        self.background.feedback = None;
        self.spawn_api(
            cx,
            async move {
                api.send_json::<Value>(
                    Method::POST,
                    "/api/background/flush-deferred",
                    None::<&Value>,
                )
                .await
            },
            |view, result, cx| {
                view.background.busy = false;
                view.background.feedback = Some(match result {
                    Ok(v) => {
                        let flushed =
                            v.get("flushed").and_then(Value::as_u64).unwrap_or(0) as usize;
                        (
                            format!(
                                "Delivered {}.",
                                count_noun(flushed, "deferred notice", "deferred notices")
                            ),
                            false,
                        )
                    }
                    Err(err) => (err.message, true),
                });
                view.hide_note_later(|v| Some(&mut v.background.feedback), cx);
                view.refresh_background(cx);
            },
        );
    }

    pub(super) fn update_heartbeat_settings(&mut self, payload: Value, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        if self.background.busy {
            return;
        }
        self.background.busy = true;
        self.background.feedback = None;
        self.spawn_api(
            cx,
            async move {
                api.send_json::<Value>(Method::PUT, "/api/heartbeat/settings", Some(&payload))
                    .await
            },
            |view, result, cx| {
                view.background.busy = false;
                match result {
                    Ok(value) => {
                        view.background.settings = Some(parse_settings(&value));
                        view.background.feedback =
                            Some(("Background settings saved.".to_owned(), false));
                    }
                    Err(err) => {
                        view.background.feedback = Some((err.message, true));
                    }
                }
                view.hide_note_later(|v| Some(&mut v.background.feedback), cx);
            },
        );
    }

    pub(super) fn set_goal_loop_enabled(
        &mut self,
        id: String,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        if self.background.busy {
            return;
        }
        self.background.busy = true;
        self.background.feedback = None;
        let path = format!("/api/agent-loops/{}", ApiClient::path_segment(&id));
        let payload = json!({ "enabled": enabled });
        self.spawn_api(
            cx,
            async move {
                api.send_json::<Value>(Method::PATCH, &path, Some(&payload))
                    .await
            },
            move |view, result, cx| {
                view.background.busy = false;
                let msg = if enabled {
                    "Goal resumed."
                } else {
                    "Goal paused."
                };
                view.background.feedback = Some(match result {
                    Ok(_) => (msg.to_owned(), false),
                    Err(err) => (err.message, true),
                });
                view.hide_note_later(|v| Some(&mut v.background.feedback), cx);
                view.refresh_background(cx);
            },
        );
    }

    pub(super) fn set_follow_up_status(
        &mut self,
        id: String,
        status: &'static str,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        if self.background.busy {
            return;
        }
        self.background.busy = true;
        self.background.feedback = None;
        let path = format!("/api/heartbeat/goals/{}", ApiClient::path_segment(&id));
        let payload = json!({ "status": status });
        self.spawn_api(
            cx,
            async move {
                api.send_json::<Value>(Method::PATCH, &path, Some(&payload))
                    .await
            },
            move |view, result, cx| {
                view.background.busy = false;
                view.background.feedback = Some(match result {
                    Ok(_) => (format!("Follow-up updated to {status}."), false),
                    Err(err) => (err.message, true),
                });
                view.hide_note_later(|v| Some(&mut v.background.feedback), cx);
                view.refresh_background(cx);
            },
        );
    }

    pub(super) fn delete_background_target(
        &mut self,
        target: ConfirmDeleteTarget,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        if self.background.busy {
            return;
        }
        self.background.busy = true;
        self.background.confirm_delete = None;
        self.background.feedback = None;
        let (path, done_msg) = match &target {
            ConfirmDeleteTarget::GoalLoop(id) => (
                format!("/api/agent-loops/{}", ApiClient::path_segment(id)),
                "Goal deleted.",
            ),
            ConfirmDeleteTarget::FollowUp(id) => (
                format!("/api/heartbeat/goals/{}", ApiClient::path_segment(id)),
                "Follow-up deleted.",
            ),
        };
        self.spawn_api(
            cx,
            async move {
                api.send_json::<Value>(Method::DELETE, &path, None::<&Value>)
                    .await
            },
            move |view, result, cx| {
                view.background.busy = false;
                view.background.feedback = Some(match result {
                    Ok(_) => (done_msg.to_owned(), false),
                    Err(err) => (err.message, true),
                });
                view.hide_note_later(|v| Some(&mut v.background.feedback), cx);
                view.refresh_background(cx);
            },
        );
    }
}

pub fn render_background_section(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let mut root = v_flex()
        .w_full()
        .gap(GROUP_GAP)
        .child(page_header("Background", rush));
    if let Some((message, is_error)) = view.background.feedback.as_ref() {
        root = root.child(inline_feedback(message, *is_error, rush));
    }
    root.child(render_running_now_group(view, rush, cx))
        .child(render_limits_group(view, rush, cx))
        .child(render_attention_guard_group(view, rush, cx))
        .child(render_heartbeat_controls(view, rush, cx))
        .child(render_goal_loops_group(view, rush, cx))
        .child(render_follow_ups_group(view, rush, cx))
        .into_any_element()
}

fn note(text: &str, rush: &RushTheme) -> AnyElement {
    crate::theme::note(text.to_owned(), rush)
        .py_4()
        .into_any_element()
}

fn loading_row(text: &str, rush: &RushTheme) -> AnyElement {
    loading_line(text.to_owned(), rush)
        .py_4()
        .into_any_element()
}

fn load_error(err: &str, rush: &RushTheme) -> AnyElement {
    div()
        .py_3()
        .child(inline_feedback(
            &crate::theme::plain_reason(err),
            true,
            rush,
        ))
        .into_any_element()
}

fn render_running_now_group(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let busy = view.background.busy;
    let rows: Vec<AnyElement> = match view.background.status.as_ref() {
        None => vec![loading_row("Loading live status", rush)],
        Some(Err(err)) => vec![load_error(err, rush)],
        Some(Ok(status)) => {
            let mut items = vec![
                settings_row(
                    "Inbox workers",
                    None,
                    Some("Teammate inbox tasks executing right now.".to_owned()),
                    [tag(
                        format!(
                            "{} / {}",
                            status.inbox_workers_active, status.inbox_workers_limit
                        ),
                        if status.inbox_workers_active > 0 {
                            TagTone::Accent
                        } else {
                            TagTone::Neutral
                        },
                        rush,
                    )
                    .into_any_element()],
                    rush,
                )
                .into_any_element(),
                settings_row(
                    "Follow-up checks",
                    None,
                    Some("Isolated Board assignment checks executing right now.".to_owned()),
                    [tag(
                        format!("{} / {}", status.follow_ups_active, status.follow_ups_limit),
                        if status.follow_ups_active > 0 {
                            TagTone::Accent
                        } else {
                            TagTone::Neutral
                        },
                        rush,
                    )
                    .into_any_element()],
                    rush,
                )
                .into_any_element(),
                settings_row(
                    "Subagents",
                    None,
                    Some("Child subagent runs executing right now.".to_owned()),
                    [tag(
                        format!("{} / {}", status.subagents_active, status.subagents_limit),
                        if status.subagents_active > 0 {
                            TagTone::Accent
                        } else {
                            TagTone::Neutral
                        },
                        rush,
                    )
                    .into_any_element()],
                    rush,
                )
                .into_any_element(),
            ];
            for (idx, run) in status.active_runs.iter().enumerate() {
                let run_id = run.id.clone();
                let label = if run.title.trim().is_empty() {
                    "Background task".to_owned()
                } else {
                    run.title.clone()
                };
                items.push(
                    settings_row(
                        label,
                        Some(status_line(
                            status_tone(&run.state),
                            status_label(&run.state),
                            None,
                            run.state == "running",
                            rush,
                        )),
                        None,
                        [secondary_button(("bg-run-stop", idx))
                            .label("Stop")
                            .disabled(busy)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.abort_background_run(run_id.clone(), cx);
                            }))
                            .into_any_element()],
                        rush,
                    )
                    .into_any_element(),
                );
            }
            items
        }
    };
    settings_group(
        Some("Running now"),
        None,
        Some("Live worker utilization and active background tasks."),
        rows,
        rush,
    )
    .into_any_element()
}

fn render_limits_group(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let busy = view.background.busy;
    let rows: Vec<AnyElement> = match view.background.policy.as_ref() {
        None => vec![loading_row("Loading runtime limits", rush)],
        Some(Err(err)) => vec![load_error(err, rush)],
        Some(Ok(policy)) => {
            let e1 = cx.entity();
            let e2 = cx.entity();
            let e3 = cx.entity();
            let e4 = cx.entity();
            let e5 = cx.entity();
            vec![
                settings_row(
                    "Inbox workers",
                    None,
                    Some("Maximum concurrent teammate inbox workers.".to_owned()),
                    [segmented(
                        "limit-inbox-workers",
                        &INBOX_WORKER_OPTIONS,
                        policy.max_concurrent_inbox_workers,
                        rush,
                        move |limit, _, cx| {
                            e1.update(cx, |this, cx| {
                                this.patch_runtime_config(
                                    json!({ "limits": { "max_concurrent_inbox_workers": limit } }),
                                    cx,
                                );
                            });
                        },
                    )
                    .disabled(busy)
                    .into_any_element()],
                    rush,
                )
                .into_any_element(),
                settings_row(
                    "Follow-up checks",
                    None,
                    Some("Maximum concurrent Board follow-up checks.".to_owned()),
                    [segmented(
                        "limit-follow-up-workers",
                        &FOLLOW_UP_WORKER_OPTIONS,
                        policy.max_concurrent_follow_ups,
                        rush,
                        move |limit, _, cx| {
                            e2.update(cx, |this, cx| {
                                this.patch_runtime_config(
                                    json!({ "limits": { "max_concurrent_follow_ups": limit } }),
                                    cx,
                                );
                            });
                        },
                    )
                    .disabled(busy)
                    .into_any_element()],
                    rush,
                )
                .into_any_element(),
                settings_row(
                    "Max concurrent subagents",
                    None,
                    Some("Maximum concurrent child subagents across all conversations.".to_owned()),
                    [segmented(
                        "limit-subagent-workers",
                        &SUBAGENT_WORKER_OPTIONS,
                        policy.max_concurrent_subagents,
                        rush,
                        move |limit, _, cx| {
                            e5.update(cx, |this, cx| {
                                this.patch_runtime_config(
                                    json!({ "limits": { "max_concurrent_subagents": limit } }),
                                    cx,
                                );
                            });
                        },
                    )
                    .disabled(busy)
                    .into_any_element()],
                    rush,
                )
                .into_any_element(),
                settings_row(
                    "Recurring routines",
                    None,
                    Some("Maximum enabled routines and goals across all bots.".to_owned()),
                    [segmented(
                        "limit-active-routines",
                        &ROUTINE_CAP_OPTIONS,
                        policy.max_active_routines,
                        rush,
                        move |limit, _, cx| {
                            e3.update(cx, |this, cx| {
                                this.patch_runtime_config(
                                    json!({ "limits": { "max_active_routines": limit } }),
                                    cx,
                                );
                            });
                        },
                    )
                    .disabled(busy)
                    .into_any_element()],
                    rush,
                )
                .into_any_element(),
                settings_row(
                    "One-shot check-ins",
                    None,
                    Some("Maximum pending one-shot check-ins across all bots.".to_owned()),
                    [segmented(
                        "limit-active-one-shots",
                        &ONE_SHOT_CAP_OPTIONS,
                        policy.max_active_one_shots,
                        rush,
                        move |limit, _, cx| {
                            e4.update(cx, |this, cx| {
                                this.patch_runtime_config(
                                    json!({ "limits": { "max_active_one_shots": limit } }),
                                    cx,
                                );
                            });
                        },
                    )
                    .disabled(busy)
                    .into_any_element()],
                    rush,
                )
                .into_any_element(),
            ]
        }
    };
    settings_group(
        Some("Runtime limits"),
        None,
        Some("Lowering a concurrency limit lets in-flight tasks finish before shrinking."),
        rows,
        rush,
    )
    .into_any_element()
}

fn render_attention_guard_group(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let busy = view.background.busy;
    let deferred_count = view
        .background
        .status
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .map(|s| s.deferred_count.max(0) as usize)
        .unwrap_or(0);
    let suppressed_24h = view
        .background
        .status
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .map(|s| s.suppressed_24h_count.max(0) as usize)
        .unwrap_or(0);

    let rows: Vec<AnyElement> = match view.background.policy.as_ref() {
        None => vec![loading_row("Loading notification policy", rush)],
        Some(Err(err)) => vec![load_error(err, rush)],
        Some(Ok(policy)) => {
            let preset = QuietHoursPreset::from_pair(
                policy.quiet_hours_start.as_deref(),
                policy.quiet_hours_end.as_deref(),
            );
            let current_tz = policy.timezone.clone();
            let quiet_note = match (
                preset,
                policy.quiet_hours_start.as_deref(),
                policy.quiet_hours_end.as_deref(),
                policy.timezone.as_deref(),
            ) {
                (QuietHoursPreset::Custom, Some(s), Some(e), Some(tz)) => {
                    format!("Active custom window: {s}–{e} ({tz}).")
                }
                (QuietHoursPreset::Custom, Some(s), Some(e), None) => {
                    format!("Active custom window: {s}–{e} (UTC).")
                }
                (_, Some(_), Some(_), Some("local")) => {
                    "Hold proactive routine, goal, and follow-up notices in local time.".to_owned()
                }
                (_, Some(_), Some(_), Some(tz)) => {
                    format!("Hold proactive routine, goal, and follow-up notices ({tz}).")
                }
                (_, Some(_), Some(_), None) => {
                    "Hold proactive routine, goal, and follow-up notices (UTC).".to_owned()
                }
                _ => "Hold proactive routine, goal, and follow-up notices during this window."
                    .to_owned(),
            };
            let e1 = cx.entity();
            let e2 = cx.entity();
            let e3 = cx.entity();
            let mut items = vec![
                settings_row(
                    "Quiet hours",
                    None,
                    Some(quiet_note),
                    [segmented(
                        "quiet-hours-preset",
                        &QUIET_PRESET_OPTIONS,
                        preset,
                        rush,
                        move |chosen, _, cx| {
                            let patch = chosen.patch_with_timezone(current_tz.as_deref());
                            e1.update(cx, |this, cx| {
                                this.patch_runtime_config(patch, cx);
                            });
                        },
                    )
                    .disabled(busy)
                    .into_any_element()],
                    rush,
                )
                .into_any_element(),
                settings_row(
                    "Batch into digest",
                    None,
                    Some("Deliver quiet-hours notices together when the window ends.".to_owned()),
                    [Switch::new("settings-batch-digest")
                        .checked(policy.batch_digest_during_quiet_hours)
                        .small()
                        .disabled(busy)
                        .color(rush.accent)
                        .on_change(cx.listener(|this, checked: &bool, _, cx| {
                            this.patch_runtime_config(
                                json!({ "notifications": { "batch_digest_during_quiet_hours": *checked } }),
                                cx,
                            );
                        }))
                        .into_any_element()],
                    rush,
                )
                .into_any_element(),
                settings_row(
                    "Hourly proactive limit",
                    None,
                    Some(format!(
                        "Per-chat cap per rolling hour. {} suppressed in the last 24 hours.",
                        count_noun(suppressed_24h, "notice", "notices")
                    )),
                    [segmented(
                        "notif-hourly-cap",
                        &HOURLY_CAP_OPTIONS,
                        policy.max_proactive_per_hour,
                        rush,
                        move |cap, _, cx| {
                            e2.update(cx, |this, cx| {
                                this.patch_runtime_config(
                                    json!({ "notifications": { "max_proactive_per_hour": cap } }),
                                    cx,
                                );
                            });
                        },
                    )
                    .disabled(busy)
                    .into_any_element()],
                    rush,
                )
                .into_any_element(),
                settings_row(
                    "Duplicate window",
                    None,
                    Some("Suppress repeated identical proactive messages during this window.".to_owned()),
                    [segmented(
                        "notif-dedup-window",
                        &DEDUP_WINDOW_OPTIONS,
                        policy.dedup_window_secs,
                        rush,
                        move |secs, _, cx| {
                            e3.update(cx, |this, cx| {
                                this.patch_runtime_config(
                                    json!({ "notifications": { "dedup_window_secs": secs } }),
                                    cx,
                                );
                            });
                        },
                    )
                    .disabled(busy)
                    .into_any_element()],
                    rush,
                )
                .into_any_element(),
            ];
            if deferred_count > 0 {
                items.push(
                    settings_row(
                        "Deferred notices",
                        None,
                        Some(format!(
                            "{} queued for the next digest.",
                            count_noun(deferred_count, "notice is", "notices are")
                        )),
                        [secondary_button("bg-flush-deferred")
                            .label("Deliver now")
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.flush_deferred_deliveries(cx);
                            }))
                            .into_any_element()],
                        rush,
                    )
                    .into_any_element(),
                );
            }
            items
        }
    };
    settings_group(
        Some("Quiet hours & attention guard"),
        None,
        Some(
            "Applies only to proactive background notices. Direct replies and input requests are never delayed.",
        ),
        rows,
        rush,
    )
    .into_any_element()
}

fn render_heartbeat_controls(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let busy = view.background.busy;
    let rows: Vec<AnyElement> = match view.background.settings.as_ref() {
        None => vec![loading_row("Loading background settings", rush)],
        Some(Err(err)) => vec![load_error(err, rush)],
        Some(Ok(settings)) => {
            let enabled_row = settings_row(
                "Heartbeat scheduling",
                None,
                Some(
                    "Allow scheduled Board assignment follow-ups and the runtime watchdog. \
                     No progress reports are sent."
                        .to_owned(),
                ),
                [Switch::new("settings-heartbeat-enabled")
                    .checked(settings.enabled)
                    .small()
                    .disabled(busy)
                    .color(rush.accent)
                    .on_change(cx.listener(|this, checked: &bool, _, cx| {
                        this.update_heartbeat_settings(json!({ "enabled": *checked }), cx);
                    }))
                    .into_any_element()],
                rush,
            )
            .into_any_element();

            let self_heal_row = settings_row(
                "Deterministic self-healing",
                None,
                Some(
                    "Fail orphaned runs and nudge stalled Board tasks before escalating to Needs you. \
                     Uses zero model tokens when healthy."
                        .to_owned(),
                ),
                [Switch::new("settings-self-heal-enabled")
                    .checked(settings.self_heal_enabled)
                    .small()
                    .disabled(busy || !settings.enabled)
                    .color(rush.accent)
                    .on_change(cx.listener(|this, checked: &bool, _, cx| {
                        this.update_heartbeat_settings(json!({ "selfHealEnabled": *checked }), cx);
                    }))
                    .into_any_element()],
                rush,
            )
            .into_any_element();

            let view_entity = cx.entity();
            let interval_controls = segmented(
                "reconcile-interval",
                &RECONCILE_INTERVAL_OPTIONS,
                settings.reconcile_interval_secs,
                rush,
                move |secs, _, cx| {
                    view_entity.update(cx, |this, cx| {
                        this.update_heartbeat_settings(
                            json!({ "reconcileIntervalSecs": secs }),
                            cx,
                        );
                    });
                },
            )
            .disabled(busy || !settings.enabled || !settings.self_heal_enabled)
            .into_any_element();

            let interval_row = settings_row(
                "Watchdog check interval",
                None,
                Some("How often SQLite checks for orphaned runs and stalled tasks.".to_owned()),
                [interval_controls],
                rush,
            )
            .into_any_element();

            vec![enabled_row, self_heal_row, interval_row]
        }
    };
    settings_group(
        Some("Heartbeat"),
        None,
        Some(
            "Background recovery stays quiet and never wakes an LLM for clean infrastructure checks.",
        ),
        rows,
        rush,
    )
    .into_any_element()
}

fn render_goal_loops_group(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let busy = view.background.busy;
    let rows: Vec<AnyElement> = match view.background.goal_loops.as_ref() {
        None => vec![loading_row("Loading goals", rush)],
        Some(Err(err)) => vec![load_error(err, rush)],
        Some(Ok(list)) if list.is_empty() => {
            vec![note("No long-horizon goals scheduled yet.", rush)]
        }
        Some(Ok(list)) => list
            .iter()
            .enumerate()
            .filter_map(|(idx, loop_item)| {
                let goal = loop_item.goal.as_ref()?;
                let key = format!("goal:{}", loop_item.id);
                let open = view.background.expanded.contains(&key);
                let display_status = if goal.goal_status == "active" && !loop_item.enabled {
                    "paused"
                } else {
                    goal.goal_status.as_str()
                };
                let status_el = status_line(
                    status_tone(display_status),
                    status_label(display_status),
                    None,
                    false,
                    rush,
                );
                let meta = format!("{}/{} checks", goal.checks_done, goal.max_checks);
                let toggle_key = key.clone();
                let header = disclosure_row(
                    ("bg-goal-toggle", idx),
                    loop_item.name.clone(),
                    h_flex()
                        .gap(px(8.0))
                        .items_center()
                        .child(tag(meta, TagTone::Neutral, rush))
                        .child(status_el),
                    open,
                    rush,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.background.expanded.insert(toggle_key.clone()) {
                        this.background.expanded.remove(&toggle_key);
                    }
                    cx.notify();
                }));

                let mut container = v_flex().w_full().py_2().gap(px(6.0)).child(header);
                if open {
                    let mut trailing: Vec<AnyElement> = Vec::new();
                    if goal.goal_status == "active" {
                        let id = loop_item.id.clone();
                        if loop_item.enabled {
                            trailing.push(
                                action_icon(("goal-pause", idx), KitIcon::Pause, "Pause")
                                    .disabled(busy)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.set_goal_loop_enabled(id.clone(), false, cx);
                                    }))
                                    .into_any_element(),
                            );
                        } else {
                            trailing.push(
                                action_icon(("goal-resume", idx), KitIcon::Play, "Resume")
                                    .disabled(busy)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.set_goal_loop_enabled(id.clone(), true, cx);
                                    }))
                                    .into_any_element(),
                            );
                        }
                    }
                    let id_del = loop_item.id.clone();
                    trailing.push(
                        action_icon(("goal-delete", idx), KitIcon::Trash, "Delete")
                            .disabled(busy)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.background.confirm_delete =
                                    Some(ConfirmDeleteTarget::GoalLoop(id_del.clone()));
                                cx.notify();
                            }))
                            .into_any_element(),
                    );

                    let detail_text = goal
                        .current_state
                        .as_deref()
                        .unwrap_or(&goal.desired_outcome)
                        .to_owned();
                    let mut details = v_flex().pl(px(22.0)).gap(px(4.0)).child(
                        div()
                            .type_size(TYPE_MICRO)
                            .text_color(rush.text_muted)
                            .child(detail_text),
                    );
                    if let Some(next_step) = goal.next_step.as_deref().filter(|s| !s.is_empty()) {
                        details = details.child(
                            div()
                                .type_size(TYPE_MICRO)
                                .text_color(rush.text_subtle)
                                .child(format!("Next: {next_step}")),
                        );
                    }
                    if let Some(blocker) = goal.blocker.as_deref().filter(|s| !s.is_empty()) {
                        details = details.child(
                            div()
                                .type_size(TYPE_MICRO)
                                .text_color(rush.danger)
                                .child(format!("Blocker: {blocker}")),
                        );
                    }
                    details = details.child(h_flex().gap(px(4.0)).pt_1().children(trailing));
                    container = container.child(details);
                }
                Some(container.into_any_element())
            })
            .collect(),
    };
    settings_group(
        Some("Goals"),
        None,
        Some("Bounded long-horizon goals managed on the unified routines scheduler."),
        rows,
        rush,
    )
    .into_any_element()
}

fn render_follow_ups_group(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let busy = view.background.busy;
    let rows: Vec<AnyElement> = match view.background.follow_ups.as_ref() {
        None => vec![loading_row("Loading Board follow-ups", rush)],
        Some(Err(err)) => vec![load_error(err, rush)],
        Some(Ok(list)) if list.is_empty() => {
            vec![note("No Board follow-ups scheduled yet.", rush)]
        }
        Some(Ok(list)) => list
            .iter()
            .enumerate()
            .map(|(idx, item)| {
                let key = format!("fu:{}", item.id);
                let open = view.background.expanded.contains(&key);
                let status_el = status_line(
                    status_tone(&item.status),
                    status_label(&item.status),
                    None,
                    false,
                    rush,
                );
                let toggle_key = key.clone();
                let header = disclosure_row(
                    ("bg-fu-toggle", idx),
                    item.display_title(),
                    h_flex()
                        .gap(px(8.0))
                        .items_center()
                        .child(tag(item.condition.clone(), TagTone::Neutral, rush))
                        .child(status_el),
                    open,
                    rush,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.background.expanded.insert(toggle_key.clone()) {
                        this.background.expanded.remove(&toggle_key);
                    }
                    cx.notify();
                }));

                let mut container = v_flex().w_full().py_2().gap(px(6.0)).child(header);
                if open {
                    let mut trailing: Vec<AnyElement> = Vec::new();
                    if item.status == "active" {
                        let id = item.id.clone();
                        trailing.push(
                            action_icon(("fu-pause", idx), KitIcon::Pause, "Pause")
                                .disabled(busy)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.set_follow_up_status(id.clone(), "paused", cx);
                                }))
                                .into_any_element(),
                        );
                    } else if matches!(item.status.as_str(), "paused" | "waiting_input") {
                        let id = item.id.clone();
                        trailing.push(
                            action_icon(("fu-resume", idx), KitIcon::Play, "Resume")
                                .disabled(busy)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.set_follow_up_status(id.clone(), "active", cx);
                                }))
                                .into_any_element(),
                        );
                    }
                    if matches!(item.status.as_str(), "active" | "paused" | "waiting_input") {
                        let id = item.id.clone();
                        trailing.push(
                            action_icon(("fu-cancel", idx), KitIcon::Ban, "Cancel")
                                .disabled(busy)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.set_follow_up_status(id.clone(), "cancelled", cx);
                                }))
                                .into_any_element(),
                        );
                    }
                    let id_del = item.id.clone();
                    trailing.push(
                        action_icon(("fu-delete", idx), KitIcon::Trash, "Delete")
                            .disabled(busy)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.background.confirm_delete =
                                    Some(ConfirmDeleteTarget::FollowUp(id_del.clone()));
                                cx.notify();
                            }))
                            .into_any_element(),
                    );

                    let mut details = v_flex().pl(px(22.0)).gap(px(4.0)).child(
                        div()
                            .type_size(TYPE_MICRO)
                            .text_color(rush.text_muted)
                            .child(item.request.clone()),
                    );
                    if let Some(blocker) = item.blocker.as_deref().filter(|s| !s.is_empty()) {
                        details = details.child(
                            div()
                                .type_size(TYPE_MICRO)
                                .text_color(rush.danger)
                                .child(format!("Blocker: {blocker}")),
                        );
                    }
                    details = details.child(h_flex().gap(px(4.0)).pt_1().children(trailing));
                    container = container.child(details);
                }
                container.into_any_element()
            })
            .collect(),
    };
    settings_group(
        Some("Board follow-ups"),
        None,
        Some("Verified one-time or recurring checks on Board task assignment."),
        rows,
        rush,
    )
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_settings_status_policy_goals_and_follow_ups() {
        let st = parse_status(&json!({
            "inboxWorkersActive": 2,
            "inboxWorkersLimit": 4,
            "followUpsActive": 1,
            "followUpsLimit": 2,
            "subagentsActive": 2,
            "subagentsLimit": 4,
            "activeRuns": [{
                "id": "r1",
                "title": "Morning check",
                "state": "running",
                "source": "routine",
                "parentSessionId": "desktop",
                "updatedAt": "2026-12-21T00:00:00Z"
            }],
            "deferredCount": 3,
            "suppressed24hCount": 5,
            "recentDeliveries": []
        }))
        .unwrap();
        assert_eq!(st.inbox_workers_active, 2);
        assert_eq!(st.subagents_active, 2);
        assert_eq!(st.subagents_limit, 4);
        assert_eq!(st.active_runs.len(), 1);
        assert_eq!(
            st.active_runs[0].parent_session_id.as_deref(),
            Some("desktop")
        );
        assert_eq!(st.deferred_count, 3);

        let pol = parse_runtime_policy(&json!({
            "limits": {
                "max_concurrent_inbox_workers": 8,
                "max_concurrent_follow_ups": 4,
                "max_concurrent_subagents": 8,
                "max_active_routines": 50,
                "max_active_one_shots": 25
            },
            "notifications": {
                "quiet_hours_start": "22:00",
                "quiet_hours_end": "08:00",
                "max_proactive_per_hour": 12,
                "dedup_window_secs": 21600,
                "batch_digest_during_quiet_hours": false
            }
        }))
        .unwrap();
        assert_eq!(pol.max_concurrent_inbox_workers, 8);
        assert_eq!(pol.max_concurrent_subagents, 8);
        assert_eq!(
            QuietHoursPreset::from_pair(
                pol.quiet_hours_start.as_deref(),
                pol.quiet_hours_end.as_deref()
            ),
            QuietHoursPreset::Late10To8
        );
        assert_eq!(
            QuietHoursPreset::from_pair(Some("21:30"), Some("06:30")),
            QuietHoursPreset::Custom
        );
        assert_eq!(
            QuietHoursPreset::from_pair(None, None),
            QuietHoursPreset::Off
        );
        assert_eq!(
            QuietHoursPreset::Late10To7.patch_with_timezone(None)["notifications"]["timezone"],
            "local"
        );
        assert_eq!(
            QuietHoursPreset::Late10To7.patch_with_timezone(Some("America/New_York"))["notifications"]
                ["timezone"],
            "America/New_York"
        );
        assert!(!pol.batch_digest_during_quiet_hours);

        let s = parse_settings(&json!({
            "enabled": true,
            "selfHealEnabled": false,
            "reconcileIntervalSecs": 300
        }))
        .unwrap();
        assert!(s.enabled);
        assert!(!s.self_heal_enabled);
        assert_eq!(s.reconcile_interval_secs, 300);

        let goals = parse_goal_loops(&json!({
            "items": [
                {
                    "id": "plain",
                    "name": "Morning digest",
                    "enabled": true
                },
                {
                    "id": "g1",
                    "name": "Keep CI green",
                    "enabled": true,
                    "goal": {
                        "desiredOutcome": "All checks pass",
                        "goalStatus": "active",
                        "checksDone": 2,
                        "maxChecks": 10,
                        "updatedAt": "2026-12-21T00:00:00Z"
                    }
                }
            ]
        }))
        .unwrap();
        assert_eq!(goals.len(), 1);
        assert_eq!(goals[0].id, "g1");

        let fus = parse_follow_ups(&json!({
            "goals": [{
                "id": "f1",
                "chatId": "c1",
                "taskId": "task-1",
                "taskTitle": "Ship release checklist",
                "request": "Watch task",
                "mode": "once",
                "condition": "assigned",
                "wakeAt": "2026-12-21T00:00:00Z",
                "status": "active"
            }]
        }))
        .unwrap();
        assert_eq!(fus.len(), 1);
        assert_eq!(fus[0].display_title(), "Ship release checklist");
    }

    #[test]
    fn failed_refresh_keeps_previously_loaded_settings_and_lists() {
        let loaded = Some(Ok(HeartbeatSettingsEntry {
            enabled: true,
            self_heal_enabled: true,
            reconcile_interval_secs: 300,
        }));
        let kept = keep_loaded(loaded.clone(), Err("offline".to_owned()));
        assert_eq!(kept, loaded);
        let first_err = keep_loaded::<HeartbeatSettingsEntry>(None, Err("offline".to_owned()));
        assert_eq!(first_err, Some(Err("offline".to_owned())));
    }
}
