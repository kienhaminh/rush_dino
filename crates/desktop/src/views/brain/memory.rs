//! The Memory and History tabs: records and pins grouped by scope, the changelog by day with
//! Undo, the filter both share, and the item inspector.

use gpui::{
    Anchor, AnyElement, Context, FontWeight, HighlightStyle, IntoElement, ParentElement as _,
    SharedString, Styled, StyledText, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{Disableable as _, Icon, h_flex, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use crate::models::brain::{
    ACTORS, BrainChange, BrainData, BrainLoad, BrainTab, EntryKind, KindFilter, MemoryEntry,
    MemoryFilter, NearCollision, StatusFilter, UNDO_REASONS, UndoState, actor_label, can_undo,
    change_kind_label, change_phrase, change_was, entry_history, entry_origin, filter_changes,
    filter_entries, format_clock, format_day, format_when, group_by_day, group_by_scope,
    memory_entries, plain_text, plural, recent_change, record_scope_key, record_state,
    scope_audience, scope_counts, sentence_case, target_bot,
};
use crate::theme::menu::{DropdownMenu as _, Menu, MenuItem};
use crate::theme::{
    ActiveRushTheme as _, RushTheme, TYPE_MICRO, TYPE_SECONDARY, TagTone, action_icon,
    ghost_button, tag,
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

    let filter_button = filter_menu(view, data, context, rush, cx);
    let top_row = view.top_row(Some(filter_button), rush, window, cx);
    let body = if view.tab == BrainTab::History {
        render_history(view, data, context, &filter, &now, rush, padding, cx)
    } else {
        render_list(view, data, context, &filter, &now, rush, padding, cx)
    };
    let main = v_flex()
        .flex_1()
        .min_w_0()
        .h_full()
        .child(top_row)
        .child(div().flex_1().min_h_0().child(body));

    let inspector = match view.inspected() {
        Some(Selected::Entry(id)) => {
            render_inspector(view, data, context, id, floating, &now, rush, cx)
        }
        _ => None,
    };
    parts::with_inspector(main, inspector, view.inspector_share, floating)
}

/// The one filter of Memory and History: scope, kind, who learned it and status. Its button
/// names what it narrows the tab to, so nothing is hidden without a word.
fn filter_menu(
    view: &BrainView,
    data: &BrainData,
    context: &BrainContext,
    rush: RushTheme,
    cx: &mut Context<BrainView>,
) -> AnyElement {
    let filter = view.filter.clone();
    let memory = view.tab == BrainTab::Memory;
    let parts = filter.parts(view.tab, &context.names);
    let narrowed = !parts.is_empty();
    let label = if narrowed {
        parts.join(", ")
    } else {
        "Filter".to_owned()
    };
    let present: Vec<&'static str> = ACTORS
        .into_iter()
        .filter(|actor| data.changes_or_empty().iter().any(|c| c.actor == *actor))
        .collect();
    // History has no scope or status, so those stand only on Memory.
    let scopes = data.records.ready().filter(|_| memory).map(|records| {
        let pins = data.pins.ready().map_or(&[][..], Vec::as_slice);
        let entries = memory_entries(records, pins, &[]);
        scope_counts(&entries, filter.status, &context.names)
    });
    let brain = cx.entity();
    crate::theme::toolbar_button("brain-filter", &rush)
        .child(
            h_flex()
                .gap_1p5()
                .items_center()
                .text_color(rush.text)
                .child(
                    Icon::new(KitIcon::ListFilter)
                        .size(crate::theme::ICON_MD)
                        .text_color(if narrowed {
                            rush.accent_text
                        } else {
                            rush.icon
                        }),
                )
                .child(div().max_w(px(FILTER_LABEL_MAX)).truncate().child(label))
                .child(crate::theme::choice_mark(&rush)),
        )
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            // One line that puts `change` into the filter, ticked while it is in force.
            let choice = |label: String, checked: bool, change: Box<dyn Fn(&mut MemoryFilter)>| {
                let brain = brain.clone();
                MenuItem::new(label)
                    .checked(checked)
                    .on_click(move |_, _, cx| {
                        brain.update(cx, |view, cx| {
                            change(&mut view.filter);
                            cx.notify();
                        });
                    })
            };
            let mut menu = menu.min_w(px(200.0));
            if let Some(scopes) = &scopes {
                let lines = scopes.iter().map(|scope| {
                    let key = scope.key.clone();
                    choice(
                        format!("{} ({})", scope.label, scope.count),
                        scope.key == filter.scope,
                        Box::new(move |filter| filter.scope = key.clone()),
                    )
                });
                menu = menu
                    .submenu("Scope", Menu::default().min_w(px(200.0)).items(lines))
                    .separator();
            }
            menu = menu
                .label("Kind")
                .items(KindFilter::ALL.into_iter().map(|kind| {
                    choice(
                        kind.label().to_owned(),
                        filter.kind == kind,
                        Box::new(move |filter| filter.kind = kind),
                    )
                }));
            menu = menu.separator().label("Learned By").item(choice(
                "Anyone".to_owned(),
                filter.actor.is_none(),
                Box::new(|filter| filter.actor = None),
            ));
            menu = menu.items(present.iter().map(|&actor| {
                choice(
                    actor_label(actor),
                    filter.actor.as_deref() == Some(actor),
                    Box::new(move |filter| filter.actor = Some(actor.to_owned())),
                )
            }));
            if memory {
                menu = menu.separator().label("Status").items(
                    [StatusFilter::InUse, StatusFilter::Retired]
                        .into_iter()
                        .map(|status| {
                            choice(
                                status.label().to_owned(),
                                filter.status == status,
                                Box::new(move |filter| filter.status = status),
                            )
                        }),
                );
            }
            if narrowed {
                menu = menu.separator().item(choice(
                    "Clear Filter".to_owned(),
                    false,
                    Box::new(|filter| *filter = MemoryFilter::default()),
                ));
            }
            menu
        })
        .into_any_element()
}

/// The filter button's label before it ends in an ellipsis.
const FILTER_LABEL_MAX: f32 = 160.0;

/// What a tab says when the search or the filter leaves nothing, with the way back.
fn nothing_matches(
    view: &BrainView,
    context: &BrainContext,
    rush: RushTheme,
    padding: gpui::Pixels,
    cx: &mut Context<BrainView>,
) -> AnyElement {
    let narrowed = !view.filter.parts(view.tab, &context.names).is_empty();
    let clear = narrowed.then(|| {
        crate::theme::secondary_button("brain-clear-filter")
            .label("Clear Filter")
            .on_click(cx.listener(|this, _, _, cx| {
                this.filter = MemoryFilter::default();
                cx.notify();
            }))
            .into_any_element()
    });
    let detail = match (narrowed, view.query.trim().is_empty()) {
        (true, true) => "The filter leaves nothing to show.",
        (true, false) => "Try another search, or clear the filter.",
        _ => "Try another search.",
    };
    parts::notice("Nothing matches", detail, clear, rush, padding)
}

/// What heads a scope's group: its bot's face, a folder for a Space, bubbles for a chat, people
/// for what the whole team shares.
fn scope_mark(key: &str, context: &BrainContext, rush: RushTheme, cx: &gpui::App) -> AnyElement {
    match key.split_once(':') {
        Some(("bot" | "agent", id)) => render_bot_avatar(
            context.agents.iter().find(|a| a.id == id),
            id,
            parts::MARK,
            cx,
        ),
        Some(("space", _)) => parts::group_icon(KitIcon::Folder, rush),
        Some(("conversation", _)) => parts::group_icon(KitIcon::MessagesSquare, rush),
        _ => parts::group_icon(KitIcon::Users, rush),
    }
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
        _ => return parts::loading(padding, rush, cx),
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

    let collisions = data.collisions.ready().map_or(&[][..], Vec::as_slice);
    let collision_section = render_collisions_section(view, collisions, data, rush, cx);
    if shown.is_empty() && collision_section.is_none() && notes.is_empty() {
        return if entries.is_empty() {
            parts::notice(
                "Nothing learned yet",
                "The bots add Memory here as they learn from your conversations.",
                None,
                rush,
                padding,
            )
        } else {
            nothing_matches(view, context, rush, padding, cx)
        };
    }
    let selected = match &view.selected {
        Some(Selected::Entry(id)) => Some(id.as_str()),
        _ => None,
    };
    let mut sections = notes;
    sections.extend(collision_section);
    for (key, items) in group_by_scope(shown, &context.names) {
        let count = items.len();
        let rows = items
            .into_iter()
            .map(|entry| {
                let is_selected = selected == Some(entry.id.as_str());
                memory_row(entry, changes, is_selected, now, rush, cx)
            })
            .collect();
        sections.push(parts::group(
            Some(scope_mark(&key, context, rush, cx)),
            context.names.label(&key),
            Some(count),
            rows,
            rush,
        ));
    }
    parts::page("brain-memory-scroll", sections, padding)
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
                "Two notes disagree".to_owned()
            } else {
                sentence_case(&col.new_record.attribute)
            };
            let app_new = view.app_state.clone();
            let app_old = view.app_state.clone();
            let app_both = view.app_state.clone();
            let id_new = col.change_id.clone();
            let id_old = col.change_id.clone();
            let id_both = col.change_id.clone();
            let version = |name: &'static str, text: &str, color: gpui::Hsla| {
                h_flex()
                    .w_full()
                    .gap_3()
                    .items_start()
                    .type_size(TYPE_SECONDARY)
                    .child(
                        div()
                            .w(px(48.0))
                            .flex_shrink_0()
                            .text_color(rush.text_subtle)
                            .child(name),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(color)
                            .child(plain_text(text)),
                    )
            };
            let content = v_flex()
                .w_full()
                .gap_2()
                .child(
                    div()
                        .type_size(TYPE_SECONDARY)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rush.text)
                        .child(title),
                )
                .child(version("Newer", &col.new_record.text, rush.text))
                .child(version("Older", &col.existing_record.text, rush.text_muted))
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
                                .label("Keep Newer")
                                .disabled(pending)
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    app_new.update(cx, |s, cx| {
                                        s.resolve_brain_collision(id_new.clone(), "keep_new", cx);
                                    });
                                })),
                        )
                        .child(
                            crate::theme::secondary_button(("col-keep-old", idx))
                                .label("Keep Older")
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
                                .label("Keep Both")
                                .disabled(pending)
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    app_both.update(cx, |s, cx| {
                                        s.resolve_brain_collision(id_both.clone(), "keep_both", cx);
                                    });
                                })),
                        ),
                );
            parts::plain_row(format!("brain-collision-{idx}"), content)
        })
        .collect();
    Some(parts::group(
        None,
        "Conflicting Memories",
        Some(collisions.len()),
        rows,
        rush,
    ))
}

/// A Memory row: the text, where it came from, what sets it apart from a plain memory, and when
/// it last changed.
fn memory_row(
    entry: &MemoryEntry,
    changes: &[BrainChange],
    selected: bool,
    now: &chrono::DateTime<chrono::Local>,
    rush: RushTheme,
    cx: &mut Context<BrainView>,
) -> AnyElement {
    let mut row = parts::Row::new(plain_text(&entry.text), entry_origin(entry));
    if entry.kind != EntryKind::Memory {
        row.tags
            .push(tag(entry.kind.label(), TagTone::Neutral, &rush).into_any_element());
    }
    if entry.staged {
        row.tags
            .push(tag("Staged", TagTone::Attention, &rush).into_any_element());
    }
    row.side = Some(
        recent_change(&entry.id, changes, now)
            .map_or_else(
                || format_day(&entry.updated_at, now),
                |recent| format!("{} {}", recent.action, recent.time),
            )
            .into(),
    );
    parts::list_row(
        format!("brain-entry-{}", entry.id),
        Selected::Entry(entry.id.clone()),
        selected,
        row,
        rush,
        cx,
    )
}

#[allow(clippy::too_many_arguments)]
fn render_history(
    view: &BrainView,
    data: &BrainData,
    context: &BrainContext,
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
        _ => return parts::loading(padding, rush, cx),
    };
    let shown = filter_changes(changes, filter.kind, filter.actor.as_deref(), &filter.query);
    if shown.is_empty() {
        return if changes.is_empty() {
            parts::notice(
                "No changes yet",
                "What the bots add, edit, retire and delete shows here.",
                None,
                rush,
                padding,
            )
        } else {
            nothing_matches(view, context, rush, padding, cx)
        };
    }
    let days = group_by_day(shown, now)
        .into_iter()
        .map(|(day, items)| {
            let rows = items
                .into_iter()
                .map(|change| history_row(view, data, context, change, now, rush, cx))
                .collect();
            parts::group(None, day, None, rows, rush)
        })
        .collect();
    parts::page("brain-history-scroll", days, padding)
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
            .flex_shrink_0()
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

/// One changelog entry in History: who did it, the text, what was done to it, when, and Undo.
/// It opens its item while that item still exists.
fn history_row(
    view: &BrainView,
    data: &BrainData,
    context: &BrainContext,
    change: &BrainChange,
    now: &chrono::DateTime<chrono::Local>,
    rush: RushTheme,
    cx: &mut Context<BrainView>,
) -> AnyElement {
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
    let mut row = parts::Row::new(
        text,
        format!("{} {}", actor_label(&change.actor), change_phrase(change)),
    );
    row.mark = Some(actor_icon(&change.actor, context, rush, cx));
    if change.kind != "memory" {
        row.tags.push(
            tag(
                change_kind_label(&change.kind).to_owned(),
                TagTone::Neutral,
                &rush,
            )
            .into_any_element(),
        );
    }
    row.side = Some(format_clock(&change.at, now).into());
    row.error = undo_error(data, change);
    // Every row keeps the column, so the times stand under each other.
    row.control = Some(
        h_flex()
            .w(px(UNDO_COLUMN))
            .justify_end()
            .children(undo_control(view, data, change, "h", rush))
            .into_any_element(),
    );
    let id = format!("brain-change-h-{}", change.id);
    match target.filter(|_| exists) {
        Some(target) => {
            // Two changes can share an item, so no row here shows as the open one.
            parts::list_row(id, Selected::Entry(target), false, row, rush, cx)
        }
        None => parts::plain_row(id, row.content(rush)),
    }
}

/// The History column for Undo / Undoing… / Undone, wide enough for the longest.
const UNDO_COLUMN: f32 = 56.0;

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
                    menu.item(MenuItem::new(*label).on_click(move |_, _, cx| {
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
    // The avatars of a scope ring in the sheet they stand on.
    let face = rush.item;
    let names = &context.names;

    let (title, body): (&str, Vec<AnyElement>) = if let Some(record) = record {
        let scope = record_scope_key(record);
        let target = record.target.as_deref().filter(|t| !t.is_empty());
        let mut facts = Vec::new();
        match target.and_then(target_bot) {
            // A targeted Guidance item reaches its target, whatever its scope.
            Some(bot) => {
                facts.push(parts::kv_row("Scope", names.label(scope), rush));
                facts.push(parts::kv_row(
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
                facts.push(parts::kv_row(
                    "Scope",
                    reach_value(&audience.bots, audience.label, context, face, rush, cx),
                    rush,
                ));
                if let Some(target) = target {
                    facts.push(parts::kv_row("Target", actor_label(target), rush));
                }
            }
        }

        if record.status == "staged" {
            facts.push(parts::kv_row("Status", "Staged until the bot sleeps", rush));
        } else if record_state(&record.status) == Some(StatusFilter::Retired) {
            facts.push(parts::kv_row("Status", StatusFilter::Retired.label(), rush));
        }
        if !record.evidence.is_empty() {
            facts.push(parts::kv_row(
                "Evidence",
                plural(record.evidence.len(), "observation", "observations"),
                rush,
            ));
        }
        facts.push(parts::kv_row(
            "Learned",
            format_day(&record.created_at, now),
            rush,
        ));
        facts.push(parts::kv_row(
            "Updated",
            format_day(&record.updated_at, now),
            rush,
        ));

        let mut body = vec![parts::quote(record.text.clone(), rush)];
        if !record.qualifiers.is_empty() {
            body.push(parts::body_text(record.qualifiers.join(", "), rush));
        }
        body.push(parts::facts("Details", facts, rush));
        if !steps.is_empty() {
            body.push(parts::section("History", parts::trail(steps, rush), rush));
        }
        let kind = if record.kind == "guidance" {
            EntryKind::Guidance
        } else {
            EntryKind::Memory
        };
        (kind.label(), body)
    } else {
        let pin = pin?;
        let status = if pin.superseded_by.is_some() {
            "Replaced"
        } else if pin.always_apply == Some(false) {
            "When relevant"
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
        let facts = vec![
            parts::kv_row(
                "Scope",
                reach_value(&audience.bots, audience.label, context, face, rush, cx),
                rush,
            ),
            parts::kv_row("Status", status, rush),
            parts::kv_row("Pinned", format_day(&pin.created_at, now), rush),
            parts::kv_row("Updated", format_day(&pin.updated_at, now), rush),
        ];
        let body = vec![
            parts::quote(pin.text.clone(), rush),
            parts::facts("Details", facts, rush),
            parts::section("History", parts::trail(steps, rush), rush),
        ];
        (EntryKind::Pinned.label(), body)
    };

    let shadow = cx.rush_theme().shadow_float();
    Some(parts::inspector(
        "brain-memory-inspector",
        title.to_owned(),
        body,
        floating,
        cx.weak_entity(),
        rush,
        shadow,
    ))
}
