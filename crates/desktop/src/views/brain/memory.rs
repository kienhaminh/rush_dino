//! The Memory and History tabs: Memory in one look (instructions, then notes folded under whom
//! they are for), the changelog with Undo, and the item inspector.

use gpui::{
    Anchor, AnyElement, Context, FontWeight, HighlightStyle, IntoElement, ParentElement as _,
    SharedString, Styled, StyledText, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{Disableable as _, Icon, h_flex, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use crate::models::brain::{
    BrainChange, BrainData, BrainLoad, BrainTab, EntryStatus, MemoryEntry, NearCollision,
    UNDO_REASONS, UndoState, action_label, actor_label, can_undo, change_phrase, change_was,
    entry_history, filter_changes, format_day, format_when, memory_entries, overview, plain_text,
    record_scope_key, record_state, scope_audience, sentence_case, target_bot,
};
use crate::theme::menu::{DropdownMenu as _, MenuItem};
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
    let top_row = view.top_row(rush, window, cx);
    let body = if view.tab == BrainTab::History {
        render_history(view, data, context, &now, rush, padding, cx)
    } else {
        render_overview(view, data, context, &now, rush, padding, cx)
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

/// What heads a scope's row: its bot's face, a folder for a Space, bubbles for a chat, people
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

/// Instructions shown before the rest wait behind Show All.
const INSTRUCTIONS_SHOWN: usize = 5;
/// The key [`BrainView::open`] keeps the unused entries under; no scope is called this.
const RETIRED: &str = "retired";
/// The key for every instruction shown.
const INSTRUCTIONS: &str = "instructions";

/// All of Memory in one look: the user's instructions a line each, then a line for everyone the
/// bots keep notes for, which opens to the notes.
fn render_overview(
    view: &BrainView,
    data: &BrainData,
    context: &BrainContext,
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
    let entries = memory_entries(records, pins);
    let searching = !view.query.trim().is_empty();
    let shown = overview(&entries, &view.query, &context.names);

    let mut sections = Vec::new();
    if let Some(error) = data.pins.error() {
        sections.push(parts::inline_note(
            format!("Couldn't load your instructions: {error}"),
            rush,
        ));
    }
    if let Some(error) = data.changes.error() {
        sections.push(parts::inline_note(
            format!("Couldn't load the changelog: {error}"),
            rush,
        ));
    }
    let collisions = data.collisions.ready().map_or(&[][..], Vec::as_slice);
    sections.extend(render_collisions_section(view, collisions, data, rush, cx));
    if shown.is_empty() && sections.is_empty() {
        return if entries.is_empty() {
            parts::notice(
                "Nothing learned yet",
                "The bots add Memory here as they learn from your conversations.",
                None,
                rush,
                padding,
            )
        } else {
            nothing_matches(rush, padding)
        };
    }

    if !shown.instructions.is_empty() {
        let count = shown.instructions.len();
        let all = searching || view.open.contains(INSTRUCTIONS) || count <= INSTRUCTIONS_SHOWN;
        let visible = if all { count } else { INSTRUCTIONS_SHOWN };
        let mut rows: Vec<AnyElement> = shown.instructions[..visible]
            .iter()
            .map(|entry| {
                // Most reach the whole team; only one that does not says whom it is for.
                let side = (entry.scope != "general").then(|| context.names.label(&entry.scope));
                entry_row(view, entry, side, rush, cx)
            })
            .collect();
        if !all {
            rows.push(parts::more_row(INSTRUCTIONS, count, rush, cx));
        }
        sections.push(parts::group(
            None,
            "Your Instructions",
            Some(count),
            rows,
            rush,
        ));
    }

    let count = shown.notes.iter().map(|(_, notes)| notes.len()).sum();
    let mut rows = Vec::new();
    for (key, notes) in shown.notes {
        let mark = scope_mark(&key, context, rush, cx);
        let label = context.names.label(&key);
        rows.push(notes_row(view, key, mark, label, &notes, now, rush, cx));
    }
    if !shown.retired.is_empty() {
        let mark = parts::group_icon(KitIcon::Archive, rush);
        rows.push(notes_row(
            view,
            RETIRED.to_owned(),
            mark,
            "No Longer Used".to_owned(),
            &shown.retired,
            now,
            rush,
            cx,
        ));
    }
    if !rows.is_empty() {
        sections.push(parts::group(
            None,
            "What Bots Remember",
            Some(count),
            rows,
            rush,
        ));
    }
    parts::page("brain-memory-scroll", sections, padding)
}

/// What a tab says when the search leaves nothing.
fn nothing_matches(rush: RushTheme, padding: gpui::Pixels) -> AnyElement {
    parts::notice(
        "Nothing matches",
        "Try another search.",
        None,
        rush,
        padding,
    )
}

/// One owner of notes: closed it shows the latest note beside the name, open it lists them all.
/// A search opens every one it found something in.
#[allow(clippy::too_many_arguments)]
fn notes_row(
    view: &BrainView,
    key: String,
    mark: AnyElement,
    label: String,
    notes: &[&MemoryEntry],
    now: &chrono::DateTime<chrono::Local>,
    rush: RushTheme,
    cx: &mut Context<BrainView>,
) -> AnyElement {
    let searching = !view.query.trim().is_empty();
    let rows = notes
        .iter()
        .map(|entry| {
            let day = format_day(&entry.updated_at, now);
            entry_row(view, entry, Some(day), rush, cx)
        })
        .collect();
    let summary = parts::Fold {
        open: searching || view.open.contains(&key),
        fixed: searching,
        key,
        mark,
        label: label.into(),
        preview: notes
            .first()
            .map(|entry| plain_text(&entry.text))
            .unwrap_or_default()
            .into(),
        count: notes.len(),
    };
    parts::fold(summary, rows, rush, cx)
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

/// One instruction or note on one line; the inspector has the rest.
fn entry_row(
    view: &BrainView,
    entry: &MemoryEntry,
    side: Option<String>,
    rush: RushTheme,
    cx: &mut Context<BrainView>,
) -> AnyElement {
    let mut row = parts::Row::new(plain_text(&entry.text));
    if entry.staged {
        row.tags
            .push(tag("Staged", TagTone::Attention, &rush).into_any_element());
    }
    row.side = side.map(Into::into);
    let item = Selected::Entry(entry.id.clone());
    let selected = view.selected.as_ref() == Some(&item);
    parts::list_row(
        format!("brain-entry-{}", entry.id),
        item,
        selected,
        row,
        rush,
        cx,
    )
}

fn render_history(
    view: &BrainView,
    data: &BrainData,
    context: &BrainContext,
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
    let shown = filter_changes(changes, &view.query);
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
            nothing_matches(rush, padding)
        };
    }
    let rows: Vec<AnyElement> = shown
        .into_iter()
        .map(|change| history_row(view, data, context, change, now, rush, cx))
        .collect();
    let sheet = crate::theme::grouped_rows(rows, &rush).into_any_element();
    parts::page("brain-history-scroll", vec![sheet], padding)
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

/// One changelog entry in History on one line: who did what, the text, when, and Undo.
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
    let did = format!(
        "{} {}",
        actor_label(&change.actor),
        action_label(&change.action).to_lowercase()
    );
    let mut row = parts::Row::named(did, text);
    row.wrap = !exists;
    row.mark = Some(actor_icon(&change.actor, context, rush, cx));
    if change.kind == "pin" {
        row.tags
            .push(tag("Instruction", TagTone::Neutral, &rush).into_any_element());
    }
    row.side = Some(format_when(&change.at, now).into());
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
        let note = record.kind == "lesson";
        let mut facts = Vec::new();
        // A note names the bot that took it as its target; its scope says whom it reaches.
        match target.and_then(target_bot).filter(|_| !note) {
            // A targeted Guidance item reaches its target, whatever its scope.
            Some(bot) => {
                facts.push(parts::kv_row(
                    "Scope",
                    reach_value(
                        std::slice::from_ref(&bot),
                        format!("{} only", names.bot(&bot)),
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
                match target.and_then(target_bot) {
                    Some(bot) if note => {
                        facts.push(parts::kv_row("Noted by", names.bot(&bot), rush));
                    }
                    _ => facts.extend(
                        target.map(|target| parts::kv_row("Target", actor_label(target), rush)),
                    ),
                }
            }
        }

        if record.status == "staged" {
            facts.push(parts::kv_row("Status", "Staged until the bot sleeps", rush));
        } else if record_state(&record.status) == Some(EntryStatus::Retired) {
            facts.push(parts::kv_row("Status", EntryStatus::Retired.label(), rush));
        }
        // The server sends no first day for a bot's note.
        if !record.created_at.is_empty() {
            facts.push(parts::kv_row(
                "Learned",
                format_day(&record.created_at, now),
                rush,
            ));
        }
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
        ("Memory", body)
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
        ("Instruction", body)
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
