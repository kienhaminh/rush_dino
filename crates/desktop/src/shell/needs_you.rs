//! Needs you: a sidebar row that counts what waits for the user in every chat, and the sheet it
//! opens at the right of the window. Each row says which bot asks and takes its answer there: a
//! paused routine run keeps going or stops, an approval is allowed or denied, and a question or
//! form opens its chat. An answer anywhere clears it everywhere (`state_needs_you.rs`).

use gpui::{
    AnyElement, App, Entity, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _,
    px,
};
use gpui_component::{Icon, h_flex, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use super::WINDOW_HEADER_HEIGHT;
use crate::models::InputRequest;
use crate::state::{AppState, NeedsYouKind, needs_you_kind};
use crate::theme::TypeScale as _;
use crate::theme::{
    ActiveRushTheme as _, DotTone, RADIUS_LG, RushTheme, TYPE_EYEBROW, TYPE_MICRO, TYPE_SECONDARY,
    ghost_button, icon_button_xs, secondary_button, section_heading, status_dot, toolbar_title,
};
use crate::views::chat::avatar::render_bot_avatar;
use crate::views::chat::paused_run::{
    KEEP_GOING_LABEL, STOP_HERE_LABEL, paused_answer, paused_detail, paused_title,
    recommends_keep_going,
};

/// Width of the floating sheet.
const SHEET_WIDTH: gpui::Pixels = px(400.0);
/// Its inset from the window's right and bottom edges.
const SHEET_INSET: gpui::Pixels = px(8.0);

/// The sidebar row under the page navigation: shown only while something waits.
pub fn nav_row(app_state: &Entity<AppState>, cx: &App) -> Option<AnyElement> {
    let rush = *cx.rush_theme();
    let state = app_state.read(cx);
    let count = state.needs_you.len();
    if count == 0 {
        return None;
    }
    let open = state.needs_you_open;
    let app_state = app_state.clone();
    Some(
        crate::theme::sidebar_row("nav-needs-you", open, &rush)
            .on_click(move |_, _, cx| app_state.update(cx, |s, cx| s.toggle_needs_you(cx)))
            .child(
                Icon::new(KitIcon::Inbox)
                    .size(crate::theme::ICON_LG)
                    .text_color(if open { rush.accent } else { rush.icon }),
            )
            .child(div().flex_1().min_w_0().truncate().child("Needs you"))
            .child(
                div()
                    .type_size(TYPE_MICRO)
                    .text_color(rush.text_subtle)
                    .child(count.to_string()),
            )
            .child(status_dot(DotTone::Attention, &rush))
            .into_any_element(),
    )
}

/// What the row's eyebrow calls a request.
fn kind_label(kind: NeedsYouKind) -> &'static str {
    match kind {
        NeedsYouKind::Paused => "Paused",
        NeedsYouKind::Approval => "Permission needed",
        NeedsYouKind::Question => "Question",
    }
}

/// The bot that asks: the card's own name, else the roster's, else Main.
fn asker_name(request: &InputRequest, state: &AppState) -> String {
    if let Some(paused) = &request.paused {
        return paused.bot_name.clone();
    }
    if let Some(approval) = &request.approval {
        return approval.bot_name.clone();
    }
    // A request without a bot is Main's.
    request
        .agent_id
        .as_deref()
        .and_then(|id| state.agents.iter().find(|agent| agent.matches_id(id)))
        .or_else(|| state.agents.iter().find(|agent| agent.is_main()))
        .map(|agent| agent.name.clone())
        .unwrap_or_else(|| "Main".to_owned())
}

/// The row's heading and the line under it.
fn row_text(request: &InputRequest) -> (String, Option<String>) {
    if let Some(paused) = &request.paused {
        let mut line = paused.summary.clone();
        if let Some(detail) = paused_detail(paused) {
            line.push(' ');
            line.push_str(&detail);
        }
        return (paused_title(paused.verdict).to_owned(), Some(line));
    }
    if let Some(approval) = &request.approval {
        return (approval.summary.clone(), approval.reason.clone());
    }
    let spec = &request.payload.spec;
    (spec.title.clone(), spec.description.clone())
}

/// The sheet, while it is open: a scrim that closes it and the floating list.
pub fn render_sheet(app_state: &Entity<AppState>, cx: &App) -> Option<AnyElement> {
    let rush = *cx.rush_theme();
    let state = app_state.read(cx);
    if !state.needs_you_open || state.needs_you.is_empty() {
        return None;
    }
    let now = chrono::Utc::now();
    let rows: Vec<AnyElement> = state
        .needs_you
        .iter()
        .enumerate()
        .map(|(index, request)| render_row(app_state, state, request, index, now, rush, cx))
        .collect();
    let count = rows.len();
    let close = app_state.clone();
    let close_scrim = app_state.clone();
    Some(
        div()
            .absolute()
            .inset_0()
            .child(
                div()
                    .id("needs-you-scrim")
                    .absolute()
                    .inset_0()
                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        close_scrim.update(cx, |s, cx| s.close_needs_you(cx));
                    }),
            )
            .child(
                v_flex()
                    .id("needs-you-sheet")
                    .occlude()
                    .absolute()
                    .top(WINDOW_HEADER_HEIGHT)
                    .right(SHEET_INSET)
                    .bottom(SHEET_INSET)
                    .w(SHEET_WIDTH)
                    .rounded(RADIUS_LG)
                    .bg(rush.raised)
                    .shadow(rush.shadow_float())
                    .child(
                        h_flex()
                            .w_full()
                            .flex_shrink_0()
                            .items_center()
                            .gap_2()
                            .px_4()
                            .pt_3()
                            .pb_2()
                            .child(
                                toolbar_title(div())
                                    .text_color(rush.text)
                                    .child("Needs you"),
                            )
                            .child(
                                div()
                                    .type_size(TYPE_SECONDARY)
                                    .text_color(rush.text_subtle)
                                    .child(count.to_string()),
                            )
                            .child(div().flex_1())
                            .child(
                                icon_button_xs("needs-you-close")
                                    .icon(KitIcon::X)
                                    .tooltip("Close")
                                    .accessibility_label("Close")
                                    .on_click(move |_, _, cx| {
                                        close.update(cx, |s, cx| s.close_needs_you(cx));
                                    }),
                            ),
                    )
                    .child(
                        v_flex()
                            .id("needs-you-list")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .px_2()
                            .pb_2()
                            .gap_1()
                            .children(rows),
                    ),
            )
            .into_any_element(),
    )
}

fn render_row(
    app_state: &Entity<AppState>,
    state: &AppState,
    request: &InputRequest,
    index: usize,
    now: chrono::DateTime<chrono::Utc>,
    rush: RushTheme,
    cx: &App,
) -> AnyElement {
    let kind = needs_you_kind(request);
    let agent = request
        .agent_id
        .as_deref()
        .and_then(|id| state.agents.iter().find(|agent| agent.matches_id(id)))
        .or_else(|| state.agents.iter().find(|agent| agent.is_main()));
    let avatar_id = request
        .agent_id
        .as_deref()
        .filter(|id| !id.trim().is_empty())
        .unwrap_or("main");
    let (title, line) = row_text(request);
    let when = request
        .created_at
        .as_deref()
        .map(|at| crate::models::spaces::ago(at, now))
        .unwrap_or_default();

    v_flex()
        .id(("needs-you-row", index))
        .w_full()
        .gap_1p5()
        .px_2()
        .py_2p5()
        .rounded(crate::theme::RADIUS_MD)
        .child(
            h_flex()
                .w_full()
                .items_center()
                .gap_2()
                .child(render_bot_avatar(agent, avatar_id, 20.0, cx))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .type_size(TYPE_SECONDARY)
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rush.text)
                        .child(asker_name(request, state)),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .type_size(TYPE_EYEBROW)
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rush.text_subtle)
                        .child(kind_label(kind)),
                )
                .child(div().flex_1())
                .child(
                    div()
                        .flex_shrink_0()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_subtle)
                        .child(when),
                ),
        )
        .child(
            v_flex()
                .w_full()
                .pl(px(28.0))
                .gap_0p5()
                .child(
                    section_heading(div())
                        .text_color(rush.text)
                        .line_clamp(2)
                        .child(title),
                )
                .when_some(line.filter(|line| !line.trim().is_empty()), |this, line| {
                    this.child(
                        div()
                            .type_size(TYPE_SECONDARY)
                            .text_color(rush.text_muted)
                            .line_clamp(3)
                            .child(line),
                    )
                }),
        )
        .child(
            h_flex()
                .w_full()
                .justify_end()
                .gap_1p5()
                .pt_0p5()
                .children(row_actions(app_state, request, kind, index)),
        )
        .into_any_element()
}

/// The answers a row takes in place; anything else opens the chat it waits in.
fn row_actions(
    app_state: &Entity<AppState>,
    request: &InputRequest,
    kind: NeedsYouKind,
    index: usize,
) -> Vec<AnyElement> {
    let open = {
        let app_state = app_state.clone();
        let request = request.clone();
        move |_: &gpui::ClickEvent, _: &mut gpui::Window, cx: &mut App| {
            app_state.update(cx, |s, cx| s.open_needs_you(&request, cx));
        }
    };
    let answer = |values: serde_json::Value| {
        let app_state = app_state.clone();
        let request_id = request.request_id.clone();
        move |_: &gpui::ClickEvent, _: &mut gpui::Window, cx: &mut App| {
            app_state.update(cx, |s, cx| {
                s.answer_needs_you(request_id.clone(), Some(values.clone()), cx)
            });
        }
    };
    let id = |name: &str| SharedString::from(format!("needs-you-{name}-{index}"));
    match (kind, &request.paused, &request.approval) {
        (NeedsYouKind::Paused, Some(paused), _) => {
            let keep_first = recommends_keep_going(paused.verdict);
            let button = |keep_going: bool| {
                let (name, label) = if keep_going {
                    ("keep", KEEP_GOING_LABEL)
                } else {
                    ("stop", STOP_HERE_LABEL)
                };
                let on_click = answer(paused_answer(paused, keep_going));
                if keep_going == keep_first {
                    secondary_button(id(name))
                        .label(label)
                        .on_click(on_click)
                        .into_any_element()
                } else {
                    ghost_button(id(name))
                        .label(label)
                        .on_click(on_click)
                        .into_any_element()
                }
            };
            vec![
                ghost_button(id("look"))
                    .label("Look at it")
                    .on_click(open)
                    .into_any_element(),
                button(!keep_first),
                button(keep_first),
            ]
        }
        (NeedsYouKind::Approval, _, Some(approval)) => {
            let value = |value: &str| serde_json::json!({ approval.field_name.clone(): value });
            vec![
                ghost_button(id("open"))
                    .label("Open")
                    .on_click(open)
                    .into_any_element(),
                ghost_button(id("deny"))
                    .label(approval.deny_label.clone())
                    .on_click(answer(value(&approval.deny_value)))
                    .into_any_element(),
                secondary_button(id("allow"))
                    .label(approval.allow_label.clone())
                    .on_click(answer(value(&approval.allow_value)))
                    .into_any_element(),
            ]
        }
        _ => vec![
            secondary_button(id("answer"))
                .label("Answer")
                .on_click(open)
                .into_any_element(),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{InputRequestPayload, InputRequestSpec, PausedVerdict, RunPausedMetadata};

    fn paused_request(verdict: PausedVerdict) -> InputRequest {
        InputRequest {
            request_id: "r1".into(),
            computer: None,
            approval: None,
            paused: Some(RunPausedMetadata {
                bot_name: "Scout".into(),
                routine: Some("Morning digest".into()),
                verdict,
                summary: "Read 40 of 60 threads.".into(),
                found: Some("Three invoices are overdue.".into()),
                repeated: None,
                steps: 100,
                field_name: "choice".into(),
                keep_going_value: "keep_going".into(),
                stop_value: "stop".into(),
            }),
            agent_id: Some("scout".into()),
            session_id: None,
            conversation_id: Some("desktop-peer:scout".into()),
            run_id: Some("run".into()),
            payload: InputRequestPayload {
                spec: InputRequestSpec {
                    kind: "question".into(),
                    version: 1,
                    columns: 1,
                    sections: Vec::new(),
                    title: "Here's what I found".into(),
                    description: None,
                    submit_label: None,
                    cancel_label: None,
                    fields: Vec::new(),
                },
            },
            created_at: None,
        }
    }

    #[test]
    fn a_paused_row_reads_as_the_card_does() {
        let request = paused_request(PausedVerdict::Found);
        assert_eq!(kind_label(needs_you_kind(&request)), "Paused");
        let (title, line) = row_text(&request);
        assert_eq!(title, "Here's what I found");
        assert_eq!(
            line.as_deref(),
            Some("Read 40 of 60 threads. Three invoices are overdue.")
        );
    }
}
