//! The card of a routine run that reached its step limit with nobody watching: how the run was
//! going, and Keep going or Stop here. The answer the server's check points to is marked
//! Recommended.

use gpui::{
    AnyElement, Context, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div,
};
use serde_json::Value;

use crate::models::{InputRequest, PausedVerdict, RunPausedMetadata};
use crate::theme::{
    CHOICE_INSET, ChoicePick, RushTheme, TYPE_SECONDARY, TypeScale as _, choice_card,
    choice_footer, choice_question, choice_row,
};
use crate::views::chat::view::ChatView;

pub(crate) const KEEP_GOING_LABEL: &str = "Keep Going";
pub(crate) const STOP_HERE_LABEL: &str = "Stop Here";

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

/// "Morning digest, paused after 100 steps".
pub(crate) fn paused_meta(paused: &RunPausedMetadata) -> String {
    let steps = format!("paused after {} steps", paused.steps);
    match paused.routine.as_deref().map(str::trim) {
        Some(routine) if !routine.is_empty() => format!("{routine}, {steps}"),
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

/// Keep going and Stop here as the choices of a choice card, the one the check points to
/// marked Recommended; how far the run got goes in the footer.
pub(crate) fn render_paused_run_card(
    req: &InputRequest,
    paused: &RunPausedMetadata,
    rush: RushTheme,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let recommended = recommends_keep_going(paused.verdict);
    let choice = |keep_going: bool| {
        let request_id = req.request_id.clone();
        let answer = paused_answer(paused, keep_going);
        choice_row(
            SharedString::from(format!(
                "paused-{}-{}",
                if keep_going { "keep" } else { "stop" },
                req.request_id
            )),
            if keep_going {
                KEEP_GOING_LABEL
            } else {
                STOP_HERE_LABEL
            },
            None,
            keep_going == recommended,
            ChoicePick::Answer,
            &rush,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.resolve_input_request(request_id.clone(), Some(answer.clone()), cx);
        }))
        .into_any_element()
    };
    let rows = [choice(true), choice(false)];
    choice_card(
        SharedString::from(format!("paused-card-{}", req.request_id)),
        &rush,
    )
    .child(choice_question(
        paused_title(paused.verdict),
        Some(paused.summary.clone().into()),
        &rush,
    ))
    .children(paused_detail(paused).map(|detail| {
        div()
            .w_full()
            .px(CHOICE_INSET)
            .pb_1p5()
            .prose_size(TYPE_SECONDARY)
            .text_color(rush.text)
            .child(detail)
    }))
    .children(rows)
    .child(choice_footer(paused_meta(paused), Vec::new(), &rush))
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
    fn paused_run_metadata_maps_verdict_to_title_recommendation_and_detail() {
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
            "Morning digest, paused after 100 steps"
        );
    }

    #[test]
    fn paused_answer_uses_server_field_and_values_and_meta_handles_unnamed_routine() {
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
