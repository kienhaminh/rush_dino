//! The Memory tab: records and pins grouped by scope, the changelog (History) with Undo, and
//! the item inspector.

use gpui::{
    Anchor, AnyElement, Context, FontWeight, HighlightStyle, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Styled, StyledText, Window, div, prelude::FluentBuilder as _,
    px,
};
use gpui_component::{
    Disableable as _, Icon, IconName, Selectable as _, h_flex,
    menu::{DropdownMenu as _, PopupMenuItem},
    scroll::ScrollableElement as _,
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use crate::models::brain::{
    ACTORS, BrainChange, BrainData, BrainLoad, EntryKind, KindFilter, MemoryEntry, MemoryFilter,
    NearCollision, Order, StatusFilter, UNDO_REASONS, UndoState, action_label, actor_label,
    can_undo, change_kind_label, change_phrase, change_was, entry_history, entry_source,
    filter_changes, filter_entries, format_day, format_when, group_by_scope, memory_entries,
    plain_text, plural, recent_change, record_scope_key, record_state, scope_audience,
    scope_counts, target_bot, uses_label,
};
use crate::theme::{
    ActiveRushTheme as _, RushTheme, SmoothHoverExt as _, TYPE_MICRO, TYPE_SECONDARY, action_icon,
    ghost_button,
};
use crate::views::chat::avatar::render_bot_avatar;

use super::parts::{self, TrailStep};
use super::{BrainContext, BrainView, Selected};
use crate::theme::TypeScale as _;

pub(super) fn render(
    view: &mut BrainView,
    data: &BrainData,
    context: &BrainContext,
    floating: bool,
    rush: RushTheme,
    window: &Window,
    cx: &mut Context<BrainView>,
) -> AnyElement {
    let padding = crate::theme::page_content_padding(window);
    let now = chrono::Local::now();
    let mut filter = view.filter.clone();
    filter.query = view.query.clone();

    let top_row = view.top_row(data, rush, window, cx);
    let header = render_header(view, data, context, rush, window, cx);
    let body = if view.history {
        render_history(view, data, &filter, &now, rush, padding, cx)
    } else {
        render_list(view, data, context, &filter, &now, rush, padding, cx)
    };
    let main = v_flex()
        .flex_1()
        .min_w_0()
        .h_full()
        .child(top_row)
        .child(header)
        .child(div().flex_1().min_h_0().child(body));

    let inspector = match &view.selected {
        Some(Selected::Entry(id)) => {
            render_inspector(view, data, context, id, floating, &now, rush, cx)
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

/// The list toolbar (mock `.br-filters`): the filter menu (kind, learned by, order, status)
/// on the left, History on the right.
fn render_header(
    view: &BrainView,
    data: &BrainData,
    context: &BrainContext,
    rush: RushTheme,
    window: &Window,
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

    let label: Vec<AnyElement> = summary
        .into_iter()
        .map(|part| div().child(part).into_any_element())
        .collect();
    let menu = ghost_button("brain-filter")
        .child(
            h_flex()
                .gap_2p5()
                .items_center()
                .text_color(rush.text)
                .child(
                    Icon::new(KitIcon::ListFilter)
                        .size(crate::theme::ICON_MD)
                        .text_color(rush.icon),
                )
                .children(label)
                .child(
                    Icon::new(IconName::ChevronDown)
                        .size(crate::theme::ICON_SM)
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

    let history_button = ghost_button("brain-history")
        .label("History")
        .selected(view.history)
        .on_click(cx.listener(|this, _, _, cx| {
            this.history = !this.history;
            cx.notify();
        }));
    let mut leading = Vec::new();
    // History has no scope, so the Scope picker shows only beside the list.
    if let Some(picker) = scope_picker(view, data, context, rush, cx) {
        leading.push(picker);
    }
    leading.push(menu.into_any_element());
    view.sub_row(
        "brain-memory-drag",
        leading,
        vec![history_button.into_any_element()],
        window,
    )
}

/// The Scope filter (All, General, each bot and space, with counts), in the second row.
fn scope_picker(
    view: &BrainView,
    data: &BrainData,
    context: &BrainContext,
    rush: RushTheme,
    cx: &mut Context<BrainView>,
) -> Option<AnyElement> {
    if view.history {
        return None;
    }
    let records = data.records.ready()?;
    let pins = data.pins.ready().map_or(&[][..], Vec::as_slice);
    let entries = memory_entries(records, pins, &[]);
    let scopes = scope_counts(&entries, view.filter.status, &context.names);
    let current = scopes.iter().find(|s| s.key == view.filter.scope);
    let current_label = current.map_or_else(|| "All".to_owned(), |s| s.label.clone());
    let current_key = view.filter.scope.clone();
    let brain = cx.entity();
    let button = ghost_button("brain-scope")
        .child(
            h_flex()
                .gap_1p5()
                .items_center()
                .text_color(rush.text)
                .child(div().text_color(rush.text_muted).child("Scope"))
                .child(div().child(current_label))
                .child(
                    Icon::new(IconName::ChevronDown)
                        .size(crate::theme::ICON_SM)
                        .text_color(rush.icon),
                ),
        )
        .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
            let mut menu = menu.min_w(px(200.0));
            for scope in &scopes {
                let brain = brain.clone();
                let key = scope.key.clone();
                menu = menu.item(
                    PopupMenuItem::new(format!("{}  {}", scope.label, scope.count))
                        .checked(scope.key == current_key)
                        .on_click(move |_, _, cx| {
                            brain.update(cx, |view, cx| {
                                view.filter.scope = key.clone();
                                cx.notify();
                            });
                        }),
                );
            }
            menu
        });
    Some(button.into_any_element())
}

#[allow(clippy::too_many_arguments)]
fn render_list(
    view: &BrainView,
    data: &BrainData,
    context: &BrainContext,
    filter: &MemoryFilter,
    now: &chrono::DateTime<chrono::Local>,
    rush: RushTheme,
    padding: gpui::Pixels,
    cx: &mut Context<BrainView>,
) -> AnyElement {
    let records = match &data.records {
        BrainLoad::Ready(records) => records,
        BrainLoad::Failed(detail) => {
            return parts::load_error(
                "brain-records-retry",
                "Couldn't load Memory",
                detail.clone(),
                reload(view),
                rush,
                padding,
            );
        }
        _ => return parts::loading("Loading Memory…", rush, padding),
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
            padding,
        ));
    }
    if let Some(error) = data.changes.error() {
        notes.push(parts::inline_note(
            format!("Couldn't load the changelog: {error}"),
            rush,
            padding,
        ));
    }

    let collisions = data.collisions.ready().map_or(&[][..], Vec::as_slice);
    let collision_section = render_collisions_section(view, collisions, data, rush, cx);
    let has_notes = !notes.is_empty();
    let body = if shown.is_empty() && collision_section.is_none() {
        let (title, detail) = if entries.is_empty() {
            (
                "Nothing learned yet",
                "The bots add Memory here as they learn from your conversations.",
            )
        } else {
            ("Nothing matches", "Try another search, scope or filter.")
        };
        parts::notice(title, detail, None, rush, padding)
    } else {
        let selected = match &view.selected {
            Some(Selected::Entry(id)) => Some(id.clone()),
            _ => None,
        };
        let groups: Vec<AnyElement> = group_by_scope(shown, &context.names)
            .into_iter()
            .map(|(label, items)| {
                let count = items.len();
                let rows: Vec<_> = items
                    .into_iter()
                    .map(|entry| {
                        let is_selected = selected.as_deref() == Some(entry.id.as_str());
                        memory_row(entry, changes, is_selected, now, rush, cx)
                    })
                    .collect();
                parts::group(label, Some(count), rows, rush)
            })
            .collect();
        div()
            .id("brain-memory-scroll")
            .size_full()
            .overflow_y_scrollbar()
            .child(
                v_flex()
                    .w_full()
                    .gap_4()
                    .px(padding)
                    .pt(if has_notes { px(0.0) } else { padding })
                    .pb(padding)
                    .children(collision_section)
                    .children(groups),
            )
            .into_any_element()
    };
    v_flex()
        .size_full()
        .gap_2()
        .when(has_notes, |this| this.pt(padding))
        .children(notes)
        .child(div().flex_1().min_h_0().child(body))
        .into_any_element()
}

/// Quiet review section shown at the top of Brain › Memory only when unresolved near collisions
/// exist. Completely hidden when empty.
fn render_collisions_section(
    view: &BrainView,
    collisions: &[NearCollision],
    data: &BrainData,
    rush: RushTheme,
    cx: &mut Context<BrainView>,
) -> Option<AnyElement> {
    if collisions.is_empty() {
        return None;
    }
    let rows: Vec<AnyElement> = collisions
        .iter()
        .enumerate()
        .map(|(idx, col)| {
            let pending = matches!(
                data.collision_action.get(&col.change_id),
                Some(UndoState::Pending)
            );
            let error = match data.collision_action.get(&col.change_id) {
                Some(UndoState::Failed(msg)) => Some(msg.clone()),
                _ => None,
            };
            let title = if col.new_record.attribute.trim().is_empty() {
                "Conflicting memory".to_owned()
            } else {
                col.new_record.attribute.clone()
            };
            let app_new = view.app_state.clone();
            let app_old = view.app_state.clone();
            let app_both = view.app_state.clone();
            let id_new = col.change_id.clone();
            let id_old = col.change_id.clone();
            let id_both = col.change_id.clone();
            v_flex()
                .id(("brain-collision", idx))
                .w_full()
                .gap_2()
                .p_3()
                .rounded(crate::theme::RADIUS_MD)
                .bg(rush.surface)
                .border_1()
                .border_color(rush.hair)
                .child(
                    div()
                        .type_size(TYPE_SECONDARY)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rush.text)
                        .child(title),
                )
                .child(
                    v_flex()
                        .gap_1()
                        .child(
                            div()
                                .type_size(TYPE_MICRO)
                                .text_color(rush.text_subtle)
                                .child("Newer"),
                        )
                        .child(
                            div()
                                .type_size(TYPE_SECONDARY)
                                .text_color(rush.text)
                                .child(col.new_record.text.clone()),
                        ),
                )
                .child(
                    v_flex()
                        .gap_1()
                        .child(
                            div()
                                .type_size(TYPE_MICRO)
                                .text_color(rush.text_subtle)
                                .child("Older"),
                        )
                        .child(
                            div()
                                .type_size(TYPE_SECONDARY)
                                .text_color(rush.text_muted)
                                .child(col.existing_record.text.clone()),
                        ),
                )
                .when_some(error, |this, err| {
                    this.child(
                        div()
                            .type_size(TYPE_MICRO)
                            .text_color(rush.danger)
                            .child(crate::theme::plain_reason(&err)),
                    )
                })
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            crate::theme::secondary_button(("col-keep-new", idx))
                                .label("Keep newer")
                                .disabled(pending)
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    app_new.update(cx, |s, cx| {
                                        s.resolve_brain_collision(id_new.clone(), "keep_new", cx);
                                    });
                                })),
                        )
                        .child(
                            crate::theme::secondary_button(("col-keep-old", idx))
                                .label("Keep older")
                                .disabled(pending)
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    app_old.update(cx, |s, cx| {
                                        s.resolve_brain_collision(
                                            id_old.clone(),
                                            "keep_existing",
                                            cx,
                                        );
                                    });
                                })),
                        )
                        .child(
                            ghost_button(("col-keep-both", idx))
                                .label("Keep both")
                                .disabled(pending)
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    app_both.update(cx, |s, cx| {
                                        s.resolve_brain_collision(id_both.clone(), "keep_both", cx);
                                    });
                                })),
                        ),
                )
                .into_any_element()
        })
        .collect();
    Some(parts::group(
        "Near collisions",
        Some(collisions.len()),
        rows,
        rush,
    ))
}

/// A Memory row (mock `.br-m`): the text, then what changed today in `accentText`, where it
/// came from, who learned it, a Guidance item's uses and the Staged marker.
fn memory_row(
    entry: &MemoryEntry,
    changes: &[BrainChange],
    selected: bool,
    now: &chrono::DateTime<chrono::Local>,
    rush: RushTheme,
    cx: &mut Context<BrainView>,
) -> impl Styled + IntoElement + use<> {
    let mut meta: Vec<AnyElement> = Vec::new();
    if let Some(recent) = recent_change(&entry.id, changes, now) {
        meta.push(
            h_flex()
                .flex_shrink_0()
                .gap_1()
                .text_color(rush.accent_text)
                .child(div().font_weight(FontWeight::MEDIUM).child(recent.action))
                .child(parts::mono(recent.time))
                .into_any_element(),
        );
    }
    meta.push(div().child(entry_source(entry)).into_any_element());
    meta.push(div().child(actor_label(&entry.actor)).into_any_element());
    if let Some(uses) = uses_label(entry) {
        meta.push(div().child(uses).into_any_element());
    }
    if entry.staged {
        meta.push(
            div()
                .text_color(rush.attention)
                .child("Staged (waits for sleep)")
                .into_any_element(),
        );
    }

    parts::list_row(
        format!("brain-entry-{}", entry.id),
        Selected::Entry(entry.id.clone()),
        selected,
        rush,
        cx,
    )
    .child(parts::row_title(plain_text(&entry.text), rush))
    .child(
        h_flex()
            .min_w_0()
            .gap_3()
            .overflow_hidden()
            .whitespace_nowrap()
            .type_size(TYPE_MICRO)
            .text_color(rush.text_subtle)
            .children(meta),
    )
}

fn render_history(
    view: &BrainView,
    data: &BrainData,
    filter: &MemoryFilter,
    now: &chrono::DateTime<chrono::Local>,
    rush: RushTheme,
    padding: gpui::Pixels,
    cx: &mut Context<BrainView>,
) -> AnyElement {
    let changes = match &data.changes {
        BrainLoad::Ready(changes) => changes,
        BrainLoad::Failed(detail) => {
            return parts::load_error(
                "brain-changes-retry",
                "Couldn't load the changelog",
                detail.clone(),
                reload(view),
                rush,
                padding,
            );
        }
        _ => return parts::loading("Loading the changelog…", rush, padding),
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
        return parts::notice(title, detail, None, rush, padding);
    }
    let count = shown.len();
    let rows: Vec<_> = shown
        .into_iter()
        .map(|change| history_row(view, data, change, now, rush, cx))
        .collect();
    div()
        .id("brain-history-scroll")
        .size_full()
        .overflow_y_scrollbar()
        .child(
            v_flex()
                .w_full()
                .px(padding)
                .py(padding)
                .child(parts::group("History", Some(count), rows, rush)),
        )
        .into_any_element()
}

/// The undo state of a change: Undone, Undoing…, the Undo menu, or nothing.
fn undo_control(
    view: &BrainView,
    data: &BrainData,
    change: &BrainChange,
    place: &'static str,
    rush: RushTheme,
) -> Option<AnyElement> {
    let undo = data.undo.get(&change.id);
    let status = |text: &'static str| {
        div()
            .h(px(24.0))
            .flex()
            .items_center()
            .px(px(UNDO_LABEL_PAD))
            .type_size(TYPE_MICRO)
            .text_color(rush.text_subtle)
            .child(text)
            .into_any_element()
    };
    if change.undone_at.is_some() || matches!(undo, Some(UndoState::Done)) {
        Some(status("Undone"))
    } else if matches!(undo, Some(UndoState::Pending)) {
        Some(status("Undoing…"))
    } else if can_undo(change, undo) {
        Some(undo_menu(view, change, place))
    } else {
        None
    }
}

fn undo_error(data: &BrainData, change: &BrainChange) -> Option<String> {
    match data.undo.get(&change.id) {
        Some(UndoState::Failed(message)) => Some(message.clone()),
        _ => None,
    }
}

/// One changelog entry in History: what was done, the text, its kind and who; it opens its
/// item while that item still exists.
fn history_row(
    view: &BrainView,
    data: &BrainData,
    change: &BrainChange,
    now: &chrono::DateTime<chrono::Local>,
    rush: RushTheme,
    cx: &mut Context<BrainView>,
) -> impl Styled + IntoElement + use<> {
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
        .as_deref()
        .or(change.previous_text.as_deref())
        .map(plain_text)
        .unwrap_or_default();

    let line = h_flex()
        .w_full()
        .min_h(px(24.0))
        .gap_2()
        .items_center()
        .child(
            div()
                .w(px(56.0))
                .flex_shrink_0()
                .type_size(TYPE_MICRO)
                .font_weight(FontWeight::MEDIUM)
                .text_color(rush.text_muted)
                .child(action_label(&change.action).to_owned()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .type_size(TYPE_SECONDARY)
                .text_color(rush.text)
                .child(text),
        )
        .child(
            div()
                .flex_shrink_0()
                .type_size(TYPE_MICRO)
                .text_color(rush.text_subtle)
                .child(format!(
                    "{}, {}",
                    change_kind_label(&change.kind),
                    actor_label(&change.actor)
                )),
        )
        .child(
            div()
                .flex_shrink_0()
                .child(parts::mono(format_when(&change.at, now)).text_color(rush.text_subtle)),
        )
        .child(
            h_flex()
                .flex_shrink_0()
                .w(px(UNDO_COLUMN))
                .justify_end()
                .children(undo_control(view, data, change, "h", rush)),
        );

    let row = v_flex()
        .id(SharedString::from(format!("brain-change-h-{}", change.id)))
        .w_full()
        .px(px(9.0))
        .py(px(7.0))
        .child(line)
        .when_some(undo_error(data, change), |this, error| {
            this.child(
                div()
                    .pl(px(64.0))
                    .child(parts::trail_detail(error, rush.danger)),
            )
        });
    match target.filter(|_| exists) {
        Some(id) => parts::activatable(
            row.cursor_pointer()
                .smooth()
                .hover_bg(rush.fill)
                .active_bg(rush.selection),
            rush,
            cx,
            move |this, window, cx| this.select(Some(Selected::Entry(id.clone())), window, cx),
        ),
        // Keep the focus ring's 1px so every row lines up.
        None => row
            .border_1()
            .border_color(gpui::transparent_black())
            .smooth(),
    }
}

/// The History column for Undo / Undoing… / Undone, wide enough for the longest.
const UNDO_COLUMN: f32 = 72.0;
/// Inset of the Undone / Undoing… status text.
const UNDO_LABEL_PAD: f32 = 6.0;

fn undo_menu(view: &BrainView, change: &BrainChange, place: &'static str) -> AnyElement {
    let app_state = view.app_state.clone();
    let change_id = change.id.clone();
    let id = SharedString::from(format!("brain-undo-{place}-{}", change.id));
    action_icon(id, KitIcon::Undo2, "Undo change")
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

/// "**Dreamer** reworded it": the actor in `text` at weight 500, the rest in the line's color.
fn actor_line(actor: &str, phrase: &str, rush: RushTheme) -> AnyElement {
    let text = format!("{actor} {phrase}");
    let bold = HighlightStyle {
        font_weight: Some(FontWeight::MEDIUM),
        color: Some(rush.text),
        ..Default::default()
    };
    StyledText::new(text)
        .with_highlights([(0..actor.len(), bold)])
        .into_any_element()
}

/// Who made a change, as the trail shows them: Main's avatar, else a plain icon.
fn actor_icon(actor: &str, context: &BrainContext, rush: RushTheme, cx: &gpui::App) -> AnyElement {
    match actor {
        "main" => render_bot_avatar(
            context.agents.iter().find(|a| a.is_main()),
            "main",
            20.0,
            cx,
        ),
        "dreamer" => parts::trail_icon(Icon::new(KitIcon::Moon), rush),
        _ => parts::trail_icon(Icon::new(KitIcon::User), rush),
    }
}

/// One change in the inspector trail: who did what, when, why, and Undo.
fn change_step(
    view: &BrainView,
    data: &BrainData,
    context: &BrainContext,
    change: &BrainChange,
    now: &chrono::DateTime<chrono::Local>,
    rush: RushTheme,
    cx: &gpui::App,
) -> TrailStep {
    let mut details = Vec::new();
    if let Some(was) = change_was(change) {
        details.push(parts::trail_detail(
            format!("Was: {}", plain_text(was)),
            rush.text_subtle,
        ));
    }
    if let Some(reason) = change.reason.as_deref().filter(|r| !r.trim().is_empty()) {
        details.push(parts::trail_detail(reason.to_owned(), rush.text_subtle));
    }
    if let Some(error) = undo_error(data, change) {
        details.push(parts::trail_detail(error, rush.danger));
    }
    TrailStep {
        icon: actor_icon(&change.actor, context, rush, cx),
        line: actor_line(&actor_label(&change.actor), &change_phrase(change), rush),
        time: Some(format_when(&change.at, now)),
        control: undo_control(view, data, change, "t", rush),
        details,
    }
}

/// "Scope: [stack] Whole team", or a Guidance target's bot.
fn reach_value(
    bots: &[String],
    label: String,
    context: &BrainContext,
    face: gpui::Hsla,
    rush: RushTheme,
    cx: &gpui::App,
) -> AnyElement {
    h_flex()
        .gap_2()
        .items_center()
        .when(!bots.is_empty(), |this| {
            this.child(parts::avatar_stack(bots, &context.agents, face, rush, cx))
        })
        .child(label)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_inspector(
    view: &BrainView,
    data: &BrainData,
    context: &BrainContext,
    id: &str,
    floating: bool,
    now: &chrono::DateTime<chrono::Local>,
    rush: RushTheme,
    cx: &mut Context<BrainView>,
) -> Option<AnyElement> {
    let record = data
        .records
        .ready()
        .and_then(|r| r.iter().find(|x| x.id == id));
    let pin = data
        .pins
        .ready()
        .and_then(|p| p.iter().find(|x| x.id == id));
    let changes = data.changes_or_empty();
    let mut steps: Vec<TrailStep> = entry_history(id, changes)
        .into_iter()
        .map(|change| change_step(view, data, context, change, now, rush, cx))
        .collect();
    // The avatars in "Who can use it" ring in the panel's own face.
    let face = if floating { rush.raised } else { rush.canvas };
    let names = &context.names;

    let (title, body): (Vec<String>, Vec<AnyElement>) = if let Some(record) = record {
        let scope = record_scope_key(record);
        let guidance = record.kind == "guidance";
        let stats = match &record.effect {
            Some(effect) if guidance => [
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
        steps.insert(
            0,
            TrailStep {
                icon: parts::trail_icon(Icon::new(KitIcon::MessageSquareText), rush),
                line: format!(
                    "Backed by {}",
                    plural(record.evidence.len(), "observation", "observations")
                )
                .into_any_element(),
                time: None,
                control: None,
                details: Vec::new(),
            },
        );

        let target = record.target.as_deref().filter(|t| !t.is_empty());
        let mut who = Vec::new();
        match target.and_then(target_bot) {
            // A targeted Guidance item reaches its target, whatever its scope.
            Some(bot) => {
                who.push(parts::kv_row("Scope", names.label(scope), rush));
                who.push(parts::kv_row(
                    "Target",
                    reach_value(
                        std::slice::from_ref(&bot),
                        names.bot(&bot),
                        context,
                        face,
                        rush,
                        cx,
                    ),
                    rush,
                ));
            }
            None => {
                let audience = scope_audience(scope, names, &context.bots);
                who.push(parts::kv_row(
                    "Scope",
                    reach_value(&audience.bots, audience.label, context, face, rush, cx),
                    rush,
                ));
                if let Some(target) = target {
                    who.push(parts::kv_row("Target", actor_label(target), rush));
                }
            }
        }

        let mut body = vec![parts::quote(record.text.clone(), rush)];
        if !record.qualifiers.is_empty() {
            body.push(parts::body_text(record.qualifiers.join(", "), rush));
        }
        body.push(parts::stats(stats, rush));
        body.push(parts::section(
            "Where it came from",
            parts::trail(steps, rush),
            rush,
        ));
        body.push(parts::section("Who can use it", who, rush));

        let mut title = vec![names.label(scope)];
        if guidance {
            title.push(EntryKind::Guidance.label().to_owned());
        }
        if record.status == "staged" {
            title.push("Staged".to_owned());
        } else if record_state(&record.status) == Some(StatusFilter::Retired) {
            title.push(StatusFilter::Retired.label().to_owned());
        }
        (title, body)
    } else {
        let pin = pin?;
        let status = if pin.superseded_by.is_some() {
            "Replaced"
        } else if pin.scope_owner.is_empty() && pin.delivered {
            "In Dino’s prompt"
        } else if pin.scope_owner.is_empty() {
            "Over Dino’s budget"
        } else if pin.delivered {
            "In prompt"
        } else {
            "Over budget"
        };
        if steps.is_empty() {
            steps.push(TrailStep {
                icon: parts::trail_icon(Icon::new(KitIcon::User), rush),
                line: "Pinned from your own words".into_any_element(),
                time: Some(format_when(&pin.created_at, now)),
                control: None,
                details: Vec::new(),
            });
        }
        let scope = pin.scope_key();
        let audience = scope_audience(&scope, names, &context.bots);
        let who = vec![parts::kv_row(
            "Scope",
            reach_value(&audience.bots, audience.label, context, face, rush, cx),
            rush,
        )];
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
            parts::section("Where it came from", parts::trail(steps, rush), rush),
            parts::section("Who can use it", who, rush),
        ];
        (
            vec![names.label(&scope), EntryKind::Pinned.label().to_owned()],
            body,
        )
    };

    let shadow = cx.rush_theme().shadow_float();
    Some(parts::inspector(
        "brain-memory-inspector",
        title.join(", "),
        body,
        floating,
        cx.listener(|this, _, window, cx| this.select(None, window, cx)),
        rush,
        shadow,
    ))
}
