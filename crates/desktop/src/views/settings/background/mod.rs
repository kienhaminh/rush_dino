//! Settings › Background: live runtime status, dynamic concurrency limits, quiet hours &
//! attention guard policy, heartbeat watchdog controls, unified long-horizon goals (from
//! `/api/agent-loops`), and Board assignment follow-ups (from `/api/heartbeat/goals`).

mod model;
mod render;

pub use model::*;
pub use render::render_background_section;

use gpui::Context;
use reqwest::Method;
use serde_json::{Value, json};

use crate::client::ApiClient;
use crate::models::keep_loaded;

use super::{SettingsView, count_noun};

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
                    let subagents: Vec<_> = s
                        .active_runs
                        .iter()
                        .filter(|run| run.source.starts_with("subagent:"))
                        .cloned()
                        .collect();
                    view.app_state.update(cx, |state, cx| {
                        let mut changed = false;
                        if state.active_background_runs != count {
                            state.active_background_runs = count;
                            changed = true;
                        }
                        if state.active_subagents != subagents {
                            state.active_subagents = subagents;
                            changed = true;
                        }
                        if changed {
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
                    keep_loaded(view.background.goal_loops.take(), next_loops);
                view.background.follow_ups =
                    keep_loaded(view.background.follow_ups.take(), next_follow_ups);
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
