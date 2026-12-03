//! The Memory tab: records and pins grouped by scope, the changelog (History) with Undo, and
//! the item inspector.

use gpui::{
    Anchor, AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Icon, IconName, Selectable as _, Sizable as _, h_flex,
    menu::{DropdownMenu as _, PopupMenuItem},
    scroll::ScrollableElement as _,
    v_flex,
};

use crate::models::brain::{
    ACTORS, BrainChange, BrainData, EntryKind, KindFilter, MemoryEntry, Order, StatusFilter,
    UNDO_REASONS, UndoState, action_label, actor_label, can_undo, change_kind_label, entry_history,
    filter_changes, filter_entries, format_day, format_when, group_by_scope, memory_entries,
    pin_topic, plural, recent_change, record_scope_key, scope_label, tier_label, verdict_label,
};
use crate::shell::{WINDOW_HEADER_HEIGHT, window_drag};
use crate::theme::{
    ActiveRushTheme as _, RADIUS_SM, RushTheme, TYPE_BODY, TYPE_MICRO, TYPE_SECONDARY, ghost_button,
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
    let mut filter = view.filter.clone();
    filter.query = view.query.clone();

    let header = render_header(view, &data, rush, cx);
    let body = if view.history {
        render_history(view, &data, &filter, &now, rush, cx)
    } else {
        render_list(view, &data, &filter, &now, rush, cx)
    };
    let main = v_flex()
        .flex_1()
        .min_w_0()
        .h_full()
        .child(header)
        .child(div().flex_1().min_h_0().child(body));

    let inspector = match &view.selected {
        Some(Selected::Entry(id)) => {
            render_inspector(view, &data, id, floating, &now, rush, window, cx)
        }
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

/// Filter menu (kind · learned by · order · status) on the left, History on the right.
fn render_header(
    view: &BrainView,
    data: &BrainData,
    rush: RushTheme,
    cx: &mut Context<BrainView>,
) -> AnyElement {
    let filter = view.filter.clone();
    let actor_text = filter
        .actor
        .as_deref()
        .map_or_else(|| "Anyone".to_owned(), actor_label);
    let mut summary = vec![
        if filter.kind == KindFilter::All {
            "All".to_owned()
        } else {
            filter.kind.label().to_owned()
        },
        actor_text,
    ];
    // History is newest first and covers every status, so only kind and actor apply there.
    let history = view.history;
    if !history {
        summary.push(filter.order.label().to_owned());
    }
    if !history && filter.status == StatusFilter::Retired {
        summary.push(filter.status.label().to_owned());
    }
    let present: Vec<&'static str> = ACTORS
        .into_iter()
        .filter(|actor| data.changes_or_empty().iter().any(|c| c.actor == *actor))
        .collect();
    let brain = cx.entity();

    let menu = ghost_button("brain-filter")
        .child(
            h_flex()
                .gap_1p5()
                .items_center()
                .child(summary.join(" · "))
                .child(
                    Icon::new(IconName::ChevronDown)
                        .size(px(12.0))
                        .text_color(rush.icon),
                ),
        )
        .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
            let set = |change: fn(&mut BrainView)| {
                let brain = brain.clone();
                move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut gpui::App| {
                    brain.update(cx, |view, cx| {
                        change(view);
                        cx.notify();
                    });
                }
            };
            let mut menu = menu.min_w(px(200.0)).label("Kind");
            for kind in KindFilter::ALL {
                let brain = brain.clone();
                menu = menu.item(
                    PopupMenuItem::new(kind.label())
                        .checked(filter.kind == kind)
                        .on_click(move |_, _, cx| {
                            brain.update(cx, |view, cx| {
                                view.filter.kind = kind;
                                cx.notify();
                            });
                        }),
                );
            }
            menu = menu.separator().label("Learned by").item(
                PopupMenuItem::new("Anyone")
                    .checked(filter.actor.is_none())
                    .on_click(set(|view| view.filter.actor = None)),
            );
            for actor in &present {
                let brain = brain.clone();
                let actor = (*actor).to_owned();
                menu = menu.item(
                    PopupMenuItem::new(actor_label(&actor))
                        .checked(filter.actor.as_deref() == Some(actor.as_str()))
                        .on_click(move |_, _, cx| {
                            brain.update(cx, |view, cx| {
                                view.filter.actor = Some(actor.clone());
                                cx.notify();
                            });
                        }),
                );
            }
            if history {
                return menu;
            }
            menu.separator()
                .label("Order")
                .item(
                    PopupMenuItem::new(Order::Recent.label())
                        .checked(filter.order == Order::Recent)
                        .on_click(set(|view| view.filter.order = Order::Recent)),
                )
                .item(
                    PopupMenuItem::new(Order::MostUsed.label())
                        .checked(filter.order == Order::MostUsed)
                        .on_click(set(|view| view.filter.order = Order::MostUsed)),
                )
                .separator()
                .label("Status")
                .item(
                    PopupMenuItem::new(StatusFilter::InUse.label())
                        .checked(filter.status == StatusFilter::InUse)
                        .on_click(set(|view| view.filter.status = StatusFilter::InUse)),
                )
                .item(
                    PopupMenuItem::new(StatusFilter::Retired.label())
                        .checked(filter.status == StatusFilter::Retired)
                        .on_click(set(|view| view.filter.status = StatusFilter::Retired)),
                )
        });

    h_flex()
        .h(WINDOW_HEADER_HEIGHT)
        .flex_shrink_0()
        .pl(px(LIST_PAD_X - 8.0))
        .pr(px(LIST_PAD_X - 8.0))
        .gap_2()
        .items_center()
        .child(menu)
        .child(window_drag(div().id("brain-memory-drag")).flex_1().h_full())
        .child(
            ghost_button("brain-history")
                .label("History")
                .selected(view.history)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.history = !this.history;
                    cx.notify();
                })),
        )
        .into_any_element()
}

fn render_list(
    view: &BrainView,
    data: &BrainData,
    filter: &crate::models::brain::MemoryFilter,
    now: &chrono::DateTime<chrono::Local>,
    rush: RushTheme,
    cx: &mut Context<BrainView>,
) -> AnyElement {
    let records = match &data.records {
        crate::models::brain::BrainLoad::Ready(records) => records,
        crate::models::brain::BrainLoad::Failed(detail) => {
            return parts::load_error(
                "brain-records-retry",
                "Couldn't load Memory",
                detail.clone(),
                reload(view),
                rush,
            );
        }
        _ => return parts::loading("Loading Memory…", rush),
    };
    let pins = data.pins.ready().map_or(&[][..], Vec::as_slice);
    let changes = data.changes_or_empty();
    let entries = memory_entries(records, pins, changes);
    let shown = filter_entries(&entries, filter);

    let mut notes = Vec::new();
    if let Some(error) = data.pins.error() {
        notes.push(parts::inline_note(
            format!("Couldn't load pinned instructions: {error}"),
            rush,
        ));
    }
    if let Some(error) = data.changes.error() {
        notes.push(parts::inline_note(
            format!("Couldn't load the changelog: {error}"),
            rush,
        ));
    }

    let body = if shown.is_empty() {
        let (title, detail) = if entries.is_empty() {
            (
                "Nothing learned yet",
                "The bots add Memory here as they learn from your conversations.",
            )
        } else {
            ("Nothing matches", "Try another search, scope or filter.")
        };
        parts::notice(title, detail, None, rush)
    } else {
        let selected = match &view.selected {
            Some(Selected::Entry(id)) => Some(id.clone()),
            _ => None,
        };
        let groups = group_by_scope(shown).into_iter().map(|(label, items)| {
            let count = items.len();
            v_flex()
                .w_full()
                .gap_px()
                .child(
                    div()
                        .px(px(10.0))
                        .pb_1()
                        .child(parts::heading(label, Some(count), rush)),
                )
                .children(items.into_iter().map(|entry| {
                    let is_selected = selected.as_deref() == Some(entry.id.as_str());
                    memory_row(entry, changes, is_selected, now, rush, cx)
                }))
        });
        div()
            .id("brain-memory-scroll")
            .size_full()
            .overflow_y_scrollbar()
            .child(
                v_flex()
                    .w_full()
                    .gap_4()
                    .px(px(LIST_PAD_X - 8.0))
                    .pt_1()
                    .pb_5()
                    .children(groups),
            )
            .into_any_element()
    };
    v_flex()
        .size_full()
        .gap_2()
        .children(notes)
        .child(div().flex_1().min_h_0().child(body))
        .into_any_element()
}

fn memory_row(
    entry: &MemoryEntry,
    changes: &[BrainChange],
    selected: bool,
    now: &chrono::DateTime<chrono::Local>,
    rush: RushTheme,
    cx: &mut Context<BrainView>,
) -> AnyElement {
    let id = entry.id.clone();
    let mut meta: Vec<AnyElement> = Vec::new();
    if let Some(recent) = recent_change(&entry.id, changes, now) {
        meta.push(
            div()
                .text_color(rush.accent_text)
                .font_weight(FontWeight::MEDIUM)
                .child(recent)
                .into_any_element(),
        );
    }
    let source = match entry.kind {
        EntryKind::Pinned => "your words".to_owned(),
        _ => plural(entry.evidence, "observation", "observations"),
    };
    meta.push(div().child(entry.kind.label()).into_any_element());
    meta.push(div().child(source).into_any_element());
    meta.push(div().child(actor_label(&entry.actor)).into_any_element());
    if let Some(uses) = entry.uses {
        meta.push(
            div()
                .child(plural(uses.max(0) as usize, "use", "uses"))
                .into_any_element(),
        );
    }
    if entry.staged {
        meta.push(
            div()
                .text_color(rush.attention)
                .child("Staged · waits for sleep")
                .into_any_element(),
        );
    }
    let meta = itertools_join(meta, rush);

    let row = v_flex()
        .id(SharedString::from(format!("brain-entry-{}", entry.id)))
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
        let next = Selected::Entry(id.clone());
        let toggled = (this.selected.as_ref() != Some(&next)).then_some(next);
        this.select(toggled, window, cx);
    })
    .child(
        div()
            .truncate()
            .text_size(TYPE_BODY)
            .line_height(px(20.0))
            .text_color(rush.text)
            .child(entry.text.clone()),
    )
    .child(
        h_flex()
            .min_w_0()
            .gap_1p5()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_size(TYPE_MICRO)
            .line_height(px(16.0))
            .text_color(rush.text_subtle)
            .children(meta),
    )
    .into_any_element()
}

/// Joins meta parts with a subtle middle dot.
fn itertools_join(parts: Vec<AnyElement>, rush: RushTheme) -> Vec<AnyElement> {
    let mut out = Vec::with_capacity(parts.len() * 2);
    for (index, part) in parts.into_iter().enumerate() {
        if index > 0 {
            out.push(
                div()
                    .text_color(rush.text_subtle)
                    .child("·")
                    .into_any_element(),
            );
        }
        out.push(part);
    }
    out
}

fn render_history(
    view: &BrainView,
    data: &BrainData,
    filter: &crate::models::brain::MemoryFilter,
    now: &chrono::DateTime<chrono::Local>,
    rush: RushTheme,
    cx: &mut Context<BrainView>,
) -> AnyElement {
    let changes = match &data.changes {
        crate::models::brain::BrainLoad::Ready(changes) => changes,
        crate::models::brain::BrainLoad::Failed(detail) => {
            return parts::load_error(
                "brain-changes-retry",
                "Couldn't load the changelog",
                detail.clone(),
                reload(view),
                rush,
            );
        }
        _ => return parts::loading("Loading the changelog…", rush),
    };
    let shown = filter_changes(changes, filter.kind, filter.actor.as_deref(), &filter.query);
    if shown.is_empty() {
        let (title, detail) = if changes.is_empty() {
            (
                "No changes yet",
                "What the bots add, edit, retire and delete shows here.",
            )
        } else {
            ("Nothing matches", "Try another search or filter.")
        };
        return parts::notice(title, detail, None, rush);
    }
    let count = shown.len();
    let rows = shown
        .into_iter()
        .map(|change| change_row(view, data, change, true, now, rush, cx));
    div()
        .id("brain-history-scroll")
        .size_full()
        .overflow_y_scrollbar()
        .child(
            v_flex()
                .w_full()
                .gap_2()
                .px(px(LIST_PAD_X - 10.0))
                .pt_1()
                .pb_5()
                .child(
                    div()
                        .px(px(10.0))
                        .child(parts::heading("History", Some(count), rush)),
                )
                .child(v_flex().w_full().gap_px().children(rows)),
        )
        .into_any_element()
}

/// One changelog entry. In History (`full`) it shows the text and kind and opens its item;
/// in the inspector trail it reads "Dreamer edited it".
fn change_row(
    view: &BrainView,
    data: &BrainData,
    change: &BrainChange,
    full: bool,
    now: &chrono::DateTime<chrono::Local>,
    rush: RushTheme,
    cx: &mut Context<BrainView>,
) -> AnyElement {
    let undo = data.undo.get(&change.id);
    let target = change
        .record_id
        .clone()
        .or_else(|| change.pin_id.clone())
        .or_else(|| (change.kind == "pin").then(|| change.id.clone()));
    let exists = target.as_ref().is_some_and(|id| {
        data.records
            .ready()
            .is_some_and(|r| r.iter().any(|x| &x.id == id))
            || data
                .pins
                .ready()
                .is_some_and(|p| p.iter().any(|x| &x.id == id))
    });

    let text = change
        .text
        .clone()
        .or_else(|| change.previous_text.clone())
        .unwrap_or_default();
    let line = if full {
        h_flex()
            .min_w_0()
            .flex_1()
            .gap_2()
            .items_center()
            .child(
                div()
                    .w(px(56.0))
                    .flex_shrink_0()
                    .text_size(TYPE_MICRO)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rush.text_muted)
                    .child(action_label(&change.action).to_owned()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(TYPE_SECONDARY)
                    .text_color(rush.text)
                    .child(text),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(TYPE_MICRO)
                    .text_color(rush.text_subtle)
                    .child(format!(
                        "{} · {}",
                        change_kind_label(&change.kind),
                        actor_label(&change.actor)
                    )),
            )
    } else {
        h_flex().min_w_0().flex_1().child(
            div()
                .min_w_0()
                .text_size(TYPE_SECONDARY)
                .line_height(px(18.0))
                .text_color(rush.text_muted)
                .child(format!(
                    "{} {} it",
                    actor_label(&change.actor),
                    action_label(&change.action).to_lowercase()
                )),
        )
    };

    let control: AnyElement = if change.undone_at.is_some() || matches!(undo, Some(UndoState::Done))
    {
        div()
            .text_size(TYPE_MICRO)
            .text_color(rush.text_subtle)
            .px(px(UNDO_LABEL_PAD))
            .child("Undone")
            .into_any_element()
    } else if matches!(undo, Some(UndoState::Pending)) {
        div()
            .text_size(TYPE_MICRO)
            .text_color(rush.text_subtle)
            .px(px(UNDO_LABEL_PAD))
            .child("Undoing…")
            .into_any_element()
    } else if can_undo(change, undo) {
        undo_menu(view, change, full, cx)
    } else {
        div().into_any_element()
    };

    let error = match undo {
        Some(UndoState::Failed(message)) => Some(message.clone()),
        _ => None,
    };
    let clickable = full && exists;
    let open = target.clone();

    let row = v_flex()
        .id(SharedString::from(format!(
            "brain-change-{}-{}",
            if full { "h" } else { "t" },
            change.id
        )))
        .w_full()
        .px(px(if clickable {
            9.0
        } else if full {
            10.0
        } else {
            0.0
        }))
        .py(px(if clickable {
            6.0
        } else if full {
            7.0
        } else {
            3.0
        }))
        .rounded(RADIUS_SM);
    let row = if clickable {
        parts::activatable(
            row.cursor_pointer().hover(|s| s.bg(rush.fill)),
            rush,
            cx,
            move |this, window, cx| {
                if let Some(id) = open.clone() {
                    this.select(Some(Selected::Entry(id)), window, cx);
                }
            },
        )
    } else {
        row
    };
    row.child(
        h_flex()
            .w_full()
            .min_h(px(24.0))
            .gap_2()
            .items_center()
            .child(line)
            .child(
                div()
                    .flex_shrink_0()
                    .child(parts::mono(format_when(&change.at, now)).text_color(rush.text_subtle)),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .when(full, |this| this.w(px(UNDO_COLUMN)))
                    .justify_end()
                    .child(control),
            ),
    )
    .when(!full, |this| {
        this.when_some(
            change.reason.clone().filter(|r| !r.is_empty()),
            |this, reason| {
                this.child(
                    div()
                        .text_size(TYPE_MICRO)
                        .line_height(px(16.0))
                        .text_color(rush.text_subtle)
                        .child(reason),
                )
            },
        )
    })
    .when_some(error, |this, error| {
        this.child(
            div()
                .pl(px(if full { 64.0 } else { 0.0 }))
                .text_size(TYPE_MICRO)
                .line_height(px(16.0))
                .text_color(rush.danger)
                .child(error),
        )
    })
    .into_any_element()
}

/// The History column for Undo / Undoing… / Undone, wide enough for the longest.
const UNDO_COLUMN: f32 = 72.0;
/// Inset of the Undone / Undoing… text, so it lines up with the Undo button's label.
const UNDO_LABEL_PAD: f32 = 6.0;

fn undo_menu(
    view: &BrainView,
    change: &BrainChange,
    full: bool,
    cx: &mut Context<BrainView>,
) -> AnyElement {
    let app_state = view.app_state.clone();
    let change_id = change.id.clone();
    let id = SharedString::from(format!(
        "brain-undo-{}-{}",
        if full { "h" } else { "t" },
        change.id
    ));
    let _ = cx;
    ghost_button(id)
        .xsmall()
        .label("Undo")
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            UNDO_REASONS
                .iter()
                .fold(menu.min_w(px(180.0)), |menu, (reason, label)| {
                    let app_state = app_state.clone();
                    let change_id = change_id.clone();
                    let reason: &'static str = reason;
                    menu.item(PopupMenuItem::new(*label).on_click(move |_, _, cx| {
                        let id = change_id.clone();
                        app_state.update(cx, |s, cx| s.undo_brain_change(id, reason, cx));
                    }))
                })
        })
        .into_any_element()
}

fn reload(view: &BrainView) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static {
    let app_state = view.app_state.clone();
    move |_, _, cx| app_state.update(cx, |s, cx| s.load_brain(cx))
}

#[allow(clippy::too_many_arguments)]
fn render_inspector(
    view: &BrainView,
    data: &BrainData,
    id: &str,
    floating: bool,
    now: &chrono::DateTime<chrono::Local>,
    rush: RushTheme,
    window: &mut Window,
    cx: &mut Context<BrainView>,
) -> Option<AnyElement> {
    let _ = window;
    let record = data
        .records
        .ready()
        .and_then(|r| r.iter().find(|x| x.id == id));
    let pin = data
        .pins
        .ready()
        .and_then(|p| p.iter().find(|x| x.id == id));
    let changes = data.changes_or_empty();
    let history = entry_history(id, changes);
    let mut trail: Vec<AnyElement> = history
        .iter()
        .map(|change| change_row(view, data, change, false, now, rush, cx))
        .collect();

    let (title, body): (String, Vec<AnyElement>) = if let Some(record) = record {
        let kind = if record.kind == "guidance" {
            "Guidance"
        } else {
            "Memory"
        };
        let stats = match &record.effect {
            Some(effect) if record.kind == "guidance" => [
                (
                    "Used",
                    plural(effect.opportunities.max(0) as usize, "time", "times"),
                ),
                ("Followed", effect.complied.to_string()),
                ("Learned", format_day(&record.created_at, now)),
            ],
            _ => [
                ("Evidence", record.evidence.len().to_string()),
                ("Updated", format_day(&record.updated_at, now)),
                ("Learned", format_day(&record.created_at, now)),
            ],
        };
        trail.insert(
            0,
            parts::body_text(
                format!(
                    "Backed by {}",
                    plural(record.evidence.len(), "observation", "observations")
                ),
                rush,
            ),
        );
        let mut who = vec![parts::kv_row("Scope", scope_label(record_scope_key(record)), rush)];
        if let Some(target) = record.target.as_ref().filter(|t| !t.is_empty()) {
            who.push(parts::kv_row("Target", actor_label(target), rush));
        }
        if !record.conditions.is_empty() {
            who.push(parts::kv_row("When", record.conditions.clone(), rush));
        }
        if !record.tier.is_empty() {
            who.push(parts::kv_row(
                "Kept in",
                tier_label(&record.tier).to_owned(),
                rush,
            ));
        }
        let status_text = if record.status == "staged" {
            "Staged (waiting for bot to sleep)".to_owned()
        } else {
            crate::models::brain::record_state(&record.status)
                .map_or_else(|| record.status.clone(), |status| status.label().to_owned())
        };
        who.push(parts::kv_row("Status", status_text, rush));
        if let Some(effect) = &record.effect {
            who.push(parts::kv_row(
                "Verdict",
                verdict_label(&effect.verdict).to_owned(),
                rush,
            ));
        }
        let mut body = vec![parts::quote(record.text.clone(), rush)];
        if !record.qualifiers.is_empty() {
            body.push(parts::body_text(record.qualifiers.join(" · "), rush));
        }
        body.push(parts::stats(stats, rush));
        body.push(parts::section("Where it came from", trail, rush));
        body.push(parts::section("Who can use it", who, rush));
        (format!("{kind} · {}", scope_label(record_scope_key(record))), body)
    } else {
        let pin = pin?;
        let status = if pin.superseded_by.is_some() {
            "Replaced"
        } else if pin.delivered {
            "In prompt"
        } else {
            "Over budget"
        };
        if trail.is_empty() {
            trail.push(parts::body_text("Pinned from your own words", rush));
        }
        let who = vec![
            parts::kv_row("Scope", "Whole team".to_owned(), rush),
            parts::kv_row("About", pin_topic(&pin.subject, &pin.attribute), rush),
        ];
        let body = vec![
            parts::quote(pin.text.clone(), rush),
            parts::stats(
                [
                    ("Status", status.to_owned()),
                    ("Updated", format_day(&pin.updated_at, now)),
                    ("Pinned", format_day(&pin.created_at, now)),
                ],
                rush,
            ),
            parts::section("Where it came from", trail, rush),
            parts::section("Who can use it", who, rush),
        ];
        (format!("{} · General", EntryKind::Pinned.label()), body)
    };

    let shadow = cx.rush_theme().shadow_float();
    Some(parts::inspector(
        "brain-memory-inspector",
        title,
        body,
        floating,
        cx.listener(|this, _, window, cx| this.select(None, window, cx)),
        rush,
        shadow,
    ))
}
