//! The Learning tab: Health Digest & SIM ledger, gap-driven Learning Agenda, and quarantined
//! `third_party` Research Briefs.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, Icon, IconName, Sizable as _, h_flex,
    input::Input,
    scroll::ScrollableElement as _,
    v_flex,
};

use crate::fonts::MONO_FONT_FAMILY;
use crate::models::brain::{
    BrainData, BrainLoad, DreamHealthDigest, LearningAgendaItem, LearningSection, ResearchBrief,
    SimEntry, UndoState, agenda_status_label, agreement_label, format_day, plural, scope_display,
    sim_status_label,
};
use crate::shell::{WINDOW_HEADER_HEIGHT, window_drag};
use crate::theme::{
    ActiveRushTheme as _, RADIUS_MD, RushTheme, TYPE_BODY, TYPE_MICRO, TYPE_SECONDARY,
    ghost_button, primary_button, secondary_button, segmented_control,
};

use super::parts::{self, LIST_PAD_X};
use super::{BrainView, Selected};

pub(super) fn render(
    view: &mut BrainView,
    floating: bool,
    rush: RushTheme,
    window: &mut Window,
    cx: &mut Context<BrainView>,
) -> AnyElement {
    let data = view.app_state.read(cx).brain.clone();
    let now = chrono::Local::now();

    let header = render_header(view, rush, cx);
    let body = match view.learning_section {
        LearningSection::Health => render_health(view, &data, &now, rush, cx),
        LearningSection::Agenda => render_agenda(view, &data, &now, rush, cx),
        LearningSection::Research => render_research(view, &data, &now, rush, cx),
    };
    let main = v_flex()
        .flex_1()
        .min_w_0()
        .h_full()
        .child(header)
        .child(div().flex_1().min_h_0().child(body));

    let inspector = match &view.selected {
        Some(Selected::SimEntry(id)) => data
            .sim
            .ready()
            .and_then(|list| list.iter().find(|e| &e.id == id))
            .map(|entry| render_sim_inspector(entry, &now, floating, rush, window, cx)),
        Some(Selected::Agenda(id)) => data
            .agenda
            .ready()
            .and_then(|list| list.iter().find(|a| &a.id == id))
            .map(|item| render_agenda_inspector(view, &data, item, &now, floating, rush, cx)),
        Some(Selected::Brief(id)) => data
            .briefs
            .ready()
            .and_then(|list| list.iter().find(|b| &b.id == id))
            .map(|brief| render_brief_inspector(brief, &now, floating, rush, cx)),
        _ => None,
    };

    if floating {
        div()
            .relative()
            .size_full()
            .child(main)
            .children(inspector)
            .into_any_element()
    } else {
        h_flex()
            .size_full()
            .child(main)
            .children(inspector)
            .into_any_element()
    }
}

fn render_header(
    view: &BrainView,
    rush: RushTheme,
    cx: &mut Context<BrainView>,
) -> AnyElement {
    let brain = cx.entity();
    let controls = segmented_control(
        "brain-learning-section",
        &[
            (LearningSection::Health, "Health"),
            (LearningSection::Agenda, "Agenda"),
            (LearningSection::Research, "Research"),
        ],
        view.learning_section,
        &rush,
        move |section, _, cx| {
            brain.update(cx, |this, cx| {
                this.learning_section = section;
                this.selected = None;
                if section != LearningSection::Agenda {
                    this.agenda_form_open = false;
                }
                cx.notify();
            });
        },
    );

    h_flex()
        .h(WINDOW_HEADER_HEIGHT)
        .flex_shrink_0()
        .pl(px(LIST_PAD_X - 8.0))
        .pr(px(LIST_PAD_X - 8.0))
        .gap_2()
        .items_center()
        .child(controls)
        .child(window_drag(div().id("brain-learning-drag")).flex_1().h_full())
        .when(view.learning_section == LearningSection::Agenda, |this| {
            let open = view.agenda_form_open;
            this.child(
                secondary_button("brain-agenda-add")
                    .small()
                    .label(if open { "Close" } else { "Add gap" })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.agenda_form_open = !this.agenda_form_open;
                        cx.notify();
                    })),
            )
        })
        .into_any_element()
}

fn render_health(
    view: &BrainView,
    data: &BrainData,
    now: &chrono::DateTime<chrono::Local>,
    rush: RushTheme,
    cx: &mut Context<BrainView>,
) -> AnyElement {
    let health = match &data.health {
        BrainLoad::Ready(health) => health,
        BrainLoad::Failed(detail) => {
            let app_state = view.app_state.clone();
            return parts::load_error(
                "brain-health-retry",
                "Couldn't load learning health",
                detail.clone(),
                move |_, _, cx| app_state.update(cx, |s, cx| s.load_brain(cx)),
                rush,
            );
        }
        _ => return parts::loading("Loading learning health…", rush),
    };

    let mut sections: Vec<AnyElement> = Vec::new();
    if health.calibration_circuit_breaker_tripped {
        sections.push(
            h_flex()
                .w_full()
                .px_3()
                .py_2p5()
                .gap_2()
                .items_center()
                .rounded(RADIUS_MD)
                .bg(rush.item)
                .child(
                    Icon::new(IconName::TriangleAlert)
                        .size(px(14.0))
                        .text_color(rush.danger),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(TYPE_SECONDARY)
                        .line_height(px(18.0))
                        .text_color(rush.danger)
                        .child(
                            "Judge calibration is below threshold. Automatic admission of new Guidance is paused.",
                        ),
                )
                .into_any_element(),
        );
    }

    sections.push(health_stats(health, rush));

    if let Some(error) = data.sim.error() {
        sections.push(parts::inline_note(
            format!("Couldn't load improvement ledger: {error}"),
            rush,
        ));
    } else if let Some(entries) = data.sim.ready() {
        let shown: Vec<&SimEntry> = entries
            .iter()
            .filter(|e| matches_query(&view.query, &[&e.issue_key, &e.target_scope, &e.target_model, &e.rationale]))
            .collect();
        let selected_id = match &view.selected {
            Some(Selected::SimEntry(id)) => Some(id.as_str()),
            _ => None,
        };
        if shown.is_empty() {
            sections.push(
                div()
                    .pt_2()
                    .text_size(TYPE_SECONDARY)
                    .text_color(rush.text_muted)
                    .child(if entries.is_empty() {
                        "No improvement ledger entries yet."
                    } else {
                        "No ledger entries match the search."
                    })
                    .into_any_element(),
            );
        } else {
            sections.push(
                v_flex()
                    .w_full()
                    .gap_px()
                    .child(div().px_2().pb_1().child(parts::heading(
                        "Improvement ledger",
                        Some(shown.len()),
                        rush,
                    )))
                    .children(shown.into_iter().map(|entry| {
                        sim_row(entry, selected_id == Some(entry.id.as_str()), now, rush, cx)
                    }))
                    .into_any_element(),
            );
        }
    }

    div()
        .id("brain-health-scroll")
        .size_full()
        .overflow_y_scrollbar()
        .child(
            v_flex()
                .w_full()
                .gap_4()
                .px(px(LIST_PAD_X - 8.0))
                .pt_2()
                .pb_5()
                .children(sections),
        )
        .into_any_element()
}

fn health_stats(health: &DreamHealthDigest, rush: RushTheme) -> AnyElement {
    let active_value = if health.guidance_staged > 0 {
        format!("{} ({} staged)", health.guidance_active, health.guidance_staged)
    } else {
        health.guidance_active.to_string()
    };
    let reverts_value = format!(
        "{} reverted · {} undone",
        health.guidance_reverted, health.operator_undos
    );
    v_flex()
        .w_full()
        .gap_2()
        .child(parts::stats(
            [
                ("Active guidance", active_value),
                ("Tool errors (7d)", health.tool_errors_7d.to_string()),
                ("Corrections (7d)", health.corrections_7d.to_string()),
            ],
            rush,
        ))
        .child(parts::stats(
            [
                ("Judge agreement", agreement_label(&health.calibration)),
                ("Reverts & undos", reverts_value),
                ("Model stale", health.sim_stale_model.to_string()),
            ],
            rush,
        ))
        .into_any_element()
}

fn sim_row(
    entry: &SimEntry,
    selected: bool,
    now: &chrono::DateTime<chrono::Local>,
    rush: RushTheme,
    cx: &mut Context<BrainView>,
) -> AnyElement {
    let id = entry.id.clone();
    let mut meta = vec![
        scope_display(&entry.target_scope),
        sim_status_label(&entry.status).to_owned(),
    ];
    if !entry.target_model.trim().is_empty() {
        meta.push(entry.target_model.clone());
    }
    meta.push(format_day(&entry.updated_at, now));

    let row = v_flex()
        .id(SharedString::from(format!("brain-sim-{}", entry.id)))
        .w_full()
        .gap(px(2.0))
        .px(px(7.0))
        .py(px(7.0))
        .rounded(px(8.0))
        .cursor_pointer()
        .when(selected, |this| this.bg(rush.selection))
        .when(!selected, |this| this.hover(|s| s.bg(rush.fill)))
        .active(|s| s.bg(rush.selection));
    parts::activatable(row, rush, cx, move |this, window, cx| {
        let next = Selected::SimEntry(id.clone());
        let toggled = (this.selected.as_ref() != Some(&next)).then_some(next);
        this.select(toggled, window, cx);
    })
    .child(
        div()
            .truncate()
            .text_size(TYPE_BODY)
            .line_height(px(20.0))
            .text_color(rush.text)
            .child(entry.issue_key.clone()),
    )
    .child(
        div()
            .truncate()
            .text_size(TYPE_MICRO)
            .line_height(px(16.0))
            .text_color(if entry.status == "stale_model" {
                rush.attention
            } else {
                rush.text_subtle
            })
            .child(meta.join(" · ")),
    )
    .into_any_element()
}

fn render_sim_inspector(
    entry: &SimEntry,
    now: &chrono::DateTime<chrono::Local>,
    floating: bool,
    rush: RushTheme,
    _window: &mut Window,
    cx: &mut Context<BrainView>,
) -> AnyElement {
    let mut rows = vec![
        parts::kv_row("Target", scope_display(&entry.target_scope), rush),
        parts::kv_row("Status", sim_status_label(&entry.status).to_owned(), rush),
        parts::kv_row("Updated", format_day(&entry.updated_at, now), rush),
    ];
    if !entry.target_model.trim().is_empty() {
        rows.push(parts::kv_row(
            "Model",
            parts::mono(entry.target_model.clone()),
            rush,
        ));
    }

    let mut body = vec![parts::quote(entry.issue_key.clone(), rush)];
    if !entry.rationale.trim().is_empty() {
        body.push(parts::body_text(entry.rationale.trim().to_owned(), rush));
    }
    body.push(parts::section("Ledger details", rows, rush));
    if !entry.predicted_effect.trim().is_empty() {
        body.push(parts::section(
            "Predicted effect",
            vec![parts::body_text(entry.predicted_effect.clone(), rush)],
            rush,
        ));
    }
    if let Some(observed) = entry.observed_effect.as_deref().filter(|s| !s.trim().is_empty()) {
        body.push(parts::section(
            "Observed effect",
            vec![parts::body_text(observed.to_owned(), rush)],
            rush,
        ));
    }
    if !entry.edit_diff.trim().is_empty() {
        body.push(parts::section(
            "Edit delta",
            vec![
                div()
                    .w_full()
                    .p_3()
                    .rounded(RADIUS_MD)
                    .bg(rush.sunken)
                    .font_family(MONO_FONT_FAMILY)
                    .text_size(TYPE_MICRO)
                    .line_height(px(18.0))
                    .text_color(rush.text)
                    .child(entry.edit_diff.trim().to_owned())
                    .into_any_element(),
            ],
            rush,
        ));
    }

    let shadow = cx.rush_theme().shadow_float();
    parts::inspector(
        "brain-sim-inspector",
        "Improvement entry".to_owned(),
        body,
        floating,
        cx.listener(|this, _, window, cx| this.select(None, window, cx)),
        rush,
        shadow,
    )
}

fn render_agenda(
    view: &BrainView,
    data: &BrainData,
    now: &chrono::DateTime<chrono::Local>,
    rush: RushTheme,
    cx: &mut Context<BrainView>,
) -> AnyElement {
    let items = match &data.agenda {
        BrainLoad::Ready(items) => items,
        BrainLoad::Failed(detail) => {
            let app_state = view.app_state.clone();
            return parts::load_error(
                "brain-agenda-retry",
                "Couldn't load learning agenda",
                detail.clone(),
                move |_, _, cx| app_state.update(cx, |s, cx| s.load_brain(cx)),
                rush,
            );
        }
        _ => return parts::loading("Loading learning agenda…", rush),
    };

    let form: Option<AnyElement> = view.agenda_form_open.then(|| {
        let busy = matches!(data.agenda_enqueue, Some(UndoState::Pending));
        let err = match &data.agenda_enqueue {
            Some(UndoState::Failed(msg)) => Some(msg.clone()),
            _ => None,
        };
        v_flex()
            .w_full()
            .p_3()
            .gap_2()
            .rounded(RADIUS_MD)
            .bg(rush.item)
            .child(
                div()
                    .text_size(TYPE_SECONDARY)
                    .text_color(rush.text)
                    .child("Queue a gap for offline web research"),
            )
            .child(Input::new(&view.agenda_scope).small())
            .child(Input::new(&view.agenda_query).small())
            .child(Input::new(&view.agenda_summary).small())
            .when_some(err, |this, msg| {
                this.child(
                    div()
                        .text_size(TYPE_MICRO)
                        .text_color(rush.danger)
                        .child(msg),
                )
            })
            .child(
                h_flex()
                    .gap_2()
                    .pt_1()
                    .child(
                        primary_button("brain-agenda-submit")
                            .small()
                            .label(if busy { "Queueing…" } else { "Queue gap" })
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, window, cx| {
                                let scope = this.agenda_scope.read(cx).value().to_string();
                                let query = this.agenda_query.read(cx).value().to_string();
                                let summary = this.agenda_summary.read(cx).value().to_string();
                                let can_close = !scope.trim().is_empty()
                                    && !query.trim().is_empty()
                                    && !summary.trim().is_empty();
                                this.app_state.update(cx, |s, cx| {
                                    s.enqueue_brain_agenda(scope, query, summary, cx);
                                });
                                if can_close {
                                    this.agenda_scope
                                        .update(cx, |i, cx| i.set_value("", window, cx));
                                    this.agenda_query
                                        .update(cx, |i, cx| i.set_value("", window, cx));
                                    this.agenda_summary
                                        .update(cx, |i, cx| i.set_value("", window, cx));
                                    this.agenda_form_open = false;
                                }
                            })),
                    )
                    .child(
                        ghost_button("brain-agenda-cancel")
                            .small()
                            .label("Cancel")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.agenda_form_open = false;
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element()
    });

    let shown: Vec<&LearningAgendaItem> = items
        .iter()
        .filter(|a| {
            matches_query(
                &view.query,
                &[&a.summary, &a.query, &a.target_scope, &a.gap_key],
            )
        })
        .collect();
    let (queued, processed): (Vec<&LearningAgendaItem>, Vec<&LearningAgendaItem>) =
        shown.into_iter().partition(|a| a.status == "queued");
    let selected_id = match &view.selected {
        Some(Selected::Agenda(id)) => Some(id.as_str()),
        _ => None,
    };

    if form.is_none() && queued.is_empty() && processed.is_empty() {
        return if items.is_empty() {
            parts::notice(
                "No recurring gaps queued",
                "Repeated tool failures and manual research gaps appear here.",
                None,
                rush,
            )
        } else {
            parts::notice("Nothing matches", "Try another search.", None, rush)
        };
    }

    let mut sections: Vec<AnyElement> = form.into_iter().collect();
    for (title, group) in [("Queued", queued), ("Processed", processed)] {
        if group.is_empty() {
            continue;
        }
        sections.push(
            v_flex()
                .w_full()
                .gap_px()
                .child(div().px_2().pb_1().child(parts::heading(
                    title,
                    Some(group.len()),
                    rush,
                )))
                .children(group.into_iter().map(|item| {
                    agenda_row(item, selected_id == Some(item.id.as_str()), now, rush, cx)
                }))
                .into_any_element(),
        );
    }

    div()
        .id("brain-agenda-scroll")
        .size_full()
        .overflow_y_scrollbar()
        .child(
            v_flex()
                .w_full()
                .gap_4()
                .px(px(LIST_PAD_X - 8.0))
                .pt_2()
                .pb_5()
                .children(sections),
        )
        .into_any_element()
}

fn agenda_row(
    item: &LearningAgendaItem,
    selected: bool,
    now: &chrono::DateTime<chrono::Local>,
    rush: RushTheme,
    cx: &mut Context<BrainView>,
) -> AnyElement {
    let id = item.id.clone();
    let meta = format!(
        "{} · Seen {} · {} · {}",
        scope_display(&item.target_scope),
        plural(item.occurrence_count.max(0) as usize, "time", "times"),
        agenda_status_label(&item.status),
        format_day(&item.updated_at, now),
    );
    let row = v_flex()
        .id(SharedString::from(format!("brain-agenda-{}", item.id)))
        .w_full()
        .gap(px(2.0))
        .px(px(7.0))
        .py(px(7.0))
        .rounded(px(8.0))
        .cursor_pointer()
        .when(selected, |this| this.bg(rush.selection))
        .when(!selected, |this| this.hover(|s| s.bg(rush.fill)))
        .active(|s| s.bg(rush.selection));
    parts::activatable(row, rush, cx, move |this, window, cx| {
        let next = Selected::Agenda(id.clone());
        let toggled = (this.selected.as_ref() != Some(&next)).then_some(next);
        this.select(toggled, window, cx);
    })
    .child(
        div()
            .truncate()
            .text_size(TYPE_BODY)
            .line_height(px(20.0))
            .text_color(rush.text)
            .child(item.summary.clone()),
    )
    .child(
        div()
            .truncate()
            .text_size(TYPE_MICRO)
            .line_height(px(16.0))
            .text_color(if item.status == "failed" {
                rush.danger
            } else {
                rush.text_subtle
            })
            .child(meta),
    )
    .into_any_element()
}

fn render_agenda_inspector(
    view: &BrainView,
    data: &BrainData,
    item: &LearningAgendaItem,
    now: &chrono::DateTime<chrono::Local>,
    floating: bool,
    rush: RushTheme,
    cx: &mut Context<BrainView>,
) -> AnyElement {
    let action_state = data.agenda_action.get(&item.id);
    let busy = matches!(action_state, Some(UndoState::Pending));
    let rows = vec![
        parts::kv_row("Scope", scope_display(&item.target_scope), rush),
        parts::kv_row("Status", agenda_status_label(&item.status).to_owned(), rush),
        parts::kv_row("Seen", plural(item.occurrence_count.max(0) as usize, "time", "times"), rush),
        parts::kv_row("Updated", format_day(&item.updated_at, now), rush),
    ];

    let mut body = vec![
        parts::quote(item.summary.clone(), rush),
        parts::section("Details", rows, rush),
        parts::section(
            "Search query",
            vec![
                div()
                    .w_full()
                    .p_3()
                    .rounded(RADIUS_MD)
                    .bg(rush.sunken)
                    .font_family(MONO_FONT_FAMILY)
                    .text_size(TYPE_MICRO)
                    .line_height(px(18.0))
                    .text_color(rush.text)
                    .child(item.query.clone())
                    .into_any_element(),
            ],
            rush,
        ),
    ];
    if let Some(err) = item.last_error.as_deref().filter(|e| !e.trim().is_empty()) {
        body.push(parts::inline_note(err.to_owned(), rush));
    }
    if let Some(UndoState::Failed(err)) = action_state {
        body.push(parts::inline_note(err.clone(), rush));
    }
    if item.status == "queued" {
        let app_state = view.app_state.clone();
        let id = item.id.clone();
        body.push(
            secondary_button("brain-agenda-dismiss")
                .small()
                .label(if busy { "Dismissing…" } else { "Dismiss gap" })
                .disabled(busy)
                .on_click(move |_, _, cx| {
                    let id = id.clone();
                    app_state.update(cx, |s, cx| s.dismiss_brain_agenda(id, cx));
                })
                .into_any_element(),
        );
    }

    let shadow = cx.rush_theme().shadow_float();
    parts::inspector(
        "brain-agenda-inspector",
        "Learning gap".to_owned(),
        body,
        floating,
        cx.listener(|this, _, window, cx| this.select(None, window, cx)),
        rush,
        shadow,
    )
}

fn render_research(
    view: &BrainView,
    data: &BrainData,
    now: &chrono::DateTime<chrono::Local>,
    rush: RushTheme,
    cx: &mut Context<BrainView>,
) -> AnyElement {
    let briefs = match &data.briefs {
        BrainLoad::Ready(briefs) => briefs,
        BrainLoad::Failed(detail) => {
            let app_state = view.app_state.clone();
            return parts::load_error(
                "brain-research-retry",
                "Couldn't load research briefs",
                detail.clone(),
                move |_, _, cx| app_state.update(cx, |s, cx| s.load_brain(cx)),
                rush,
            );
        }
        _ => return parts::loading("Loading research briefs…", rush),
    };

    let shown: Vec<&ResearchBrief> = briefs
        .iter()
        .filter(|b| matches_query(&view.query, &[&b.query, &b.summary, &b.target_scope]))
        .collect();
    if shown.is_empty() {
        return if briefs.is_empty() {
            parts::notice(
                "No research briefs yet",
                "Quarantined web research for queued learning gaps shows here.",
                None,
                rush,
            )
        } else {
            parts::notice("Nothing matches", "Try another search.", None, rush)
        };
    }

    let selected_id = match &view.selected {
        Some(Selected::Brief(id)) => Some(id.as_str()),
        _ => None,
    };

    div()
        .id("brain-research-scroll")
        .size_full()
        .overflow_y_scrollbar()
        .child(
            v_flex()
                .w_full()
                .gap_3()
                .px(px(LIST_PAD_X - 8.0))
                .pt_2()
                .pb_5()
                .child(
                    div()
                        .px_2()
                        .text_size(TYPE_MICRO)
                        .line_height(px(16.0))
                        .text_color(rush.text_subtle)
                        .child(
                            "Third-party web research stays read-only and never edits prompts, Guidance, or skills directly.",
                        ),
                )
                .child(
                    v_flex()
                        .w_full()
                        .gap_px()
                        .child(div().px_2().pb_1().child(parts::heading(
                            "Research briefs",
                            Some(shown.len()),
                            rush,
                        )))
                        .children(shown.into_iter().map(|brief| {
                            brief_row(brief, selected_id == Some(brief.id.as_str()), now, rush, cx)
                        })),
                ),
        )
        .into_any_element()
}

fn brief_row(
    brief: &ResearchBrief,
    selected: bool,
    now: &chrono::DateTime<chrono::Local>,
    rush: RushTheme,
    cx: &mut Context<BrainView>,
) -> AnyElement {
    let id = brief.id.clone();
    let flagged = brief.lint_status == "flagged";
    let lint_label = if flagged { "Flagged" } else { "Passed lint" };
    let meta = format!(
        "{} · {} · {} · {}",
        scope_display(&brief.target_scope),
        plural(brief.sources.len(), "source", "sources"),
        lint_label,
        format_day(&brief.freshness_at, now),
    );
    let row = v_flex()
        .id(SharedString::from(format!("brain-brief-{}", brief.id)))
        .w_full()
        .gap(px(2.0))
        .px(px(7.0))
        .py(px(7.0))
        .rounded(px(8.0))
        .cursor_pointer()
        .when(selected, |this| this.bg(rush.selection))
        .when(!selected, |this| this.hover(|s| s.bg(rush.fill)))
        .active(|s| s.bg(rush.selection));
    parts::activatable(row, rush, cx, move |this, window, cx| {
        let next = Selected::Brief(id.clone());
        let toggled = (this.selected.as_ref() != Some(&next)).then_some(next);
        this.select(toggled, window, cx);
    })
    .child(
        h_flex()
            .gap_1p5()
            .items_center()
            .when(flagged, |this| {
                this.child(
                    Icon::new(IconName::TriangleAlert)
                        .size(px(13.0))
                        .text_color(rush.danger),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(TYPE_BODY)
                    .line_height(px(20.0))
                    .text_color(rush.text)
                    .child(brief.query.clone()),
            ),
    )
    .child(
        div()
            .truncate()
            .text_size(TYPE_MICRO)
            .line_height(px(16.0))
            .text_color(if flagged {
                rush.danger
            } else {
                rush.text_subtle
            })
            .child(meta),
    )
    .into_any_element()
}

fn render_brief_inspector(
    brief: &ResearchBrief,
    now: &chrono::DateTime<chrono::Local>,
    floating: bool,
    rush: RushTheme,
    cx: &mut Context<BrainView>,
) -> AnyElement {
    let flagged = brief.lint_status == "flagged";
    let rows = vec![
        parts::kv_row("Provenance", "Third-party (quarantined)".to_owned(), rush),
        parts::kv_row(
            "Security lint",
            if flagged {
                "Flagged (blocked)".to_owned()
            } else {
                "Passed".to_owned()
            },
            rush,
        ),
        parts::kv_row("Scope", scope_display(&brief.target_scope), rush),
        parts::kv_row("Freshness", format_day(&brief.freshness_at, now), rush),
        parts::kv_row(
            "Skill proposal",
            if brief.proposal_id.is_some() {
                "Drafted for review".to_owned()
            } else {
                "None".to_owned()
            },
            rush,
        ),
    ];

    let mut body = vec![
        parts::quote(brief.query.clone(), rush),
        parts::body_text(brief.summary.clone(), rush),
        parts::section("Brief details", rows, rush),
    ];
    if !brief.lint_findings.is_empty() {
        body.push(parts::section(
            "Lint findings",
            brief
                .lint_findings
                .iter()
                .map(|finding| {
                    div()
                        .text_size(TYPE_MICRO)
                        .line_height(px(16.0))
                        .text_color(rush.danger)
                        .child(finding.clone())
                        .into_any_element()
                })
                .collect(),
            rush,
        ));
    }
    if !brief.sources.is_empty() {
        body.push(parts::section(
            "Sources",
            brief
                .sources
                .iter()
                .map(|src| {
                    v_flex()
                        .pb_1p5()
                        .gap_0p5()
                        .when(!src.title.trim().is_empty(), |this| {
                            this.child(
                                div()
                                    .text_size(TYPE_SECONDARY)
                                    .text_color(rush.text)
                                    .child(src.title.clone()),
                            )
                        })
                        .child(
                            div()
                                .text_color(rush.text_muted)
                                .child(parts::mono(src.url.clone())),
                        )
                        .into_any_element()
                })
                .collect(),
            rush,
        ));
    }

    let shadow = cx.rush_theme().shadow_float();
    parts::inspector(
        "brain-research-inspector",
        "Research brief".to_owned(),
        body,
        floating,
        cx.listener(|this, _, window, cx| this.select(None, window, cx)),
        rush,
        shadow,
    )
}

fn matches_query(query: &str, fields: &[&str]) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    let haystack = fields.join("\n").to_lowercase();
    q.split_whitespace().all(|word| haystack.contains(word))
}
