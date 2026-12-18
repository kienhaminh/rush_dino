//! The card of a routine run that reached its step limit with nobody watching: how the run was
//! going, and Keep going or Stop here. The answer the server's check points to is the main button.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, div, prelude::FluentBuilder as _,
};
use gpui_component::{h_flex, v_flex};
use serde_json::Value;

use crate::models::{InputRequest, PausedVerdict, RunPausedMetadata};
use crate::theme::{
    DotTone, RADIUS_LG, RushTheme, TYPE_BODY, TYPE_EYEBROW, TYPE_MICRO, TYPE_SECONDARY,
    TypeScale as _, ghost_action, status_dot,
};
use crate::views::chat::avatar::render_bot_avatar;
use crate::views::chat::input_requests::{CALLOUT_MAX_WIDTH, request_action_button};
use crate::views::chat::view::ChatView;

pub(crate) const KEEP_GOING_LABEL: &str = "Keep going";
pub(crate) const STOP_HERE_LABEL: &str = "Stop here";

/// The card's heading for what the check found.
pub(crate) fn paused_title(verdict: PausedVerdict) -> &'static str {
    match verdict {
        PausedVerdict::Progressing => "Keep going?",
        PausedVerdict::Found => "Here's what I found",
        PausedVerdict::Looping => "Something's wrong",
    }
}

/// Whether the check points to Keep going rather than Stop here.
pub(crate) fn recommends_keep_going(verdict: PausedVerdict) -> bool {
    verdict == PausedVerdict::Progressing
}

/// The detail under the summary: the results so far, or what the run kept doing.
pub(crate) fn paused_detail(paused: &RunPausedMetadata) -> Option<String> {
    let clean = |text: &Option<String>| {
        text.as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    match paused.verdict {
        PausedVerdict::Found => clean(&paused.found),
        PausedVerdict::Looping => clean(&paused.repeated).map(|text| format!("Kept doing: {text}")),
        PausedVerdict::Progressing => None,
    }
}

/// "Morning digest · paused after 100 steps".
pub(crate) fn paused_meta(paused: &RunPausedMetadata) -> String {
    let steps = format!("paused after {} steps", paused.steps);
    match paused.routine.as_deref().map(str::trim) {
        Some(routine) if !routine.is_empty() => format!("{routine} · {steps}"),
        _ => format!("Routine {steps}"),
    }
}

/// The answer that picks `keep_going` or Stop here.
pub(crate) fn paused_answer(paused: &RunPausedMetadata, keep_going: bool) -> Value {
    let value = if keep_going {
        &paused.keep_going_value
    } else {
        &paused.stop_value
    };
    let mut answer = serde_json::Map::new();
    answer.insert(paused.field_name.clone(), Value::String(value.clone()));
    Value::Object(answer)
}

pub(crate) fn render_paused_run_card(
    view: &ChatView,
    req: &InputRequest,
    paused: &RunPausedMetadata,
    primary: bool,
    rush: RushTheme,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let agent = req
        .agent_id
        .as_deref()
        .and_then(|id| view.transcript_agents.iter().find(|a| a.matches_id(id)))
        .or_else(|| view.transcript_agents.iter().find(|a| a.is_main()));
    let avatar_id = req
        .agent_id
        .as_deref()
        .filter(|id| !id.trim().is_empty())
        .unwrap_or("main");
    let keep_first = recommends_keep_going(paused.verdict);
    let answer_button = |keep_going: bool, cx: &mut Context<ChatView>| {
        let id = SharedString::from(format!(
            "paused-{}-{}",
            if keep_going { "keep" } else { "stop" },
            req.request_id
        ));
        let label = if keep_going {
            KEEP_GOING_LABEL
        } else {
            STOP_HERE_LABEL
        };
        let request_id = req.request_id.clone();
        let answer = paused_answer(paused, keep_going);
        let on_click = cx.listener(move |this, _, _, cx| {
            this.resolve_input_request(request_id.clone(), Some(answer.clone()), cx);
        });
        if keep_going == keep_first {
            request_action_button(id, primary)
                .label(label)
                .on_click(on_click)
                .into_any_element()
        } else {
            ghost_action(id)
                .label(label)
                .on_click(on_click)
                .into_any_element()
        }
    };
    // The answer the check points to is the main button, last in the row.
    let other = answer_button(!keep_first, cx);
    let picked = answer_button(keep_first, cx);

    v_flex()
        .id(SharedString::from(format!(
            "paused-card-{}",
            req.request_id
        )))
        .w_full()
        .max_w(CALLOUT_MAX_WIDTH)
        .p_4()
        .gap_2p5()
        .rounded(RADIUS_LG)
        .bg(rush.item)
        .border_1()
        .border_color(rush.border)
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    h_flex()
                        .min_w_0()
                        .items_center()
                        .gap_2()
                        .child(render_bot_avatar(agent, avatar_id, 24.0, cx))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .type_size(TYPE_SECONDARY)
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rush.text)
                                .child(paused.bot_name.clone()),
                        ),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap_1p5()
                        .child(status_dot(DotTone::Attention, &rush))
                        .child(
                            div()
                                .type_size(TYPE_EYEBROW)
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(rush.text_subtle)
                                .child("Paused"),
                        ),
                ),
        )
        .child(
            v_flex()
                .w_full()
                .gap_1()
                .child(
                    div()
                        .prose_size(TYPE_BODY)
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rush.text)
                        .child(paused_title(paused.verdict)),
                )
                .child(
                    div()
                        .prose_size(TYPE_SECONDARY)
                        .text_color(rush.text_muted)
                        .child(paused.summary.clone()),
                )
                .when_some(paused_detail(paused), |this, detail| {
                    this.child(
                        div()
                            .pt_1()
                            .prose_size(TYPE_SECONDARY)
                            .text_color(rush.text)
                            .child(detail),
                    )
                }),
        )
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap_3()
                .pt_1()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_subtle)
                        .child(paused_meta(paused)),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap_2()
                        .child(other)
                        .child(picked),
                ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paused(verdict: PausedVerdict) -> RunPausedMetadata {
        RunPausedMetadata {
            bot_name: "Scout".into(),
            routine: Some("Morning digest".into()),
            verdict,
            summary: "Read 40 of 60 threads.".into(),
            found: Some("Three invoices are overdue.".into()),
            repeated: Some("Opening the same page".into()),
            steps: 100,
            field_name: "choice".into(),
            keep_going_value: "keep_going".into(),
            stop_value: "stop".into(),
        }
    }

    #[test]
    fn the_card_says_what_the_check_found_and_picks_its_answer() {
        let going = paused(PausedVerdict::Progressing);
        assert_eq!(paused_title(going.verdict), "Keep going?");
        assert!(recommends_keep_going(going.verdict));
        assert_eq!(paused_detail(&going), None);

        let found = paused(PausedVerdict::Found);
        assert_eq!(paused_title(found.verdict), "Here's what I found");
        assert!(!recommends_keep_going(found.verdict));
        assert_eq!(
            paused_detail(&found).as_deref(),
            Some("Three invoices are overdue.")
        );

        let looping = paused(PausedVerdict::Looping);
        assert_eq!(
            paused_detail(&looping).as_deref(),
            Some("Kept doing: Opening the same page")
        );
        assert_eq!(
            paused_meta(&looping),
            "Morning digest · paused after 100 steps"
        );
    }

    #[test]
    fn the_answers_use_the_servers_field_and_values() {
        let card = paused(PausedVerdict::Progressing);
        assert_eq!(
            paused_answer(&card, true),
            serde_json::json!({"choice": "keep_going"})
        );
        assert_eq!(
            paused_answer(&card, false),
            serde_json::json!({"choice": "stop"})
        );
        let unnamed = RunPausedMetadata {
            routine: None,
            ..card
        };
        assert_eq!(paused_meta(&unnamed), "Routine paused after 100 steps");
    }
}
