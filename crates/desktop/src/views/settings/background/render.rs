//! Rendering for Settings › Background.

use gpui::{
    AnyElement, Context, IntoElement, ParentElement, StatefulInteractiveElement as _, Styled, div,
    px,
};
use gpui_component::{Disableable as _, Sizable as _, h_flex, switch::Switch, v_flex};
use gpui_kit_assets::IconName as KitIcon;
use serde_json::json;

use crate::theme::TypeScale as _;
use crate::theme::{
    RushTheme, TYPE_MICRO, TagTone, action_icon, disclosure_row, loading_line, secondary_button,
    segmented, tag,
};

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
