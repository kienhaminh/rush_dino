//! Rendering for Settings › Background.

use gpui::{AnyElement, Context, IntoElement, ParentElement, Styled, div};
use gpui_component::{Disableable as _, v_flex};
use serde_json::json;

use crate::theme::{RushTheme, TagTone, loading_line, secondary_button, segmented, tag, toggle};

use super::super::components::{
    GROUP_GAP, inline_feedback, page_header, settings_group, settings_row, status_line,
};
use super::super::{SettingsView, count_noun};
use super::model::*;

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
        Some("Running Now"),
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
        Some("Runtime Limits"),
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
                    [toggle("settings-batch-digest", rush)
                        .checked(policy.batch_digest_during_quiet_hours)
                        .disabled(busy)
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
                            .label("Deliver Now")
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
        Some("Quiet Hours & Attention Guard"),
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
                [toggle("settings-heartbeat-enabled", rush)
                    .checked(settings.enabled)
                    .disabled(busy)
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
                [toggle("settings-self-heal-enabled", rush)
                    .checked(settings.self_heal_enabled)
                    .disabled(busy || !settings.enabled)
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
