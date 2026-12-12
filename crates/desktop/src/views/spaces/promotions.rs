//! Dreaming's proposals to turn this Space's Memory into Knowledge pages, above the Space's
//! Knowledge list: promote or reject a pending one, undo an applied one.

use super::*;
use crate::models::spaces::open_promotions;

/// The proposals section, or nothing when the Space has none open or they are still loading.
pub(super) fn render(
    view: &SpacesView,
    space_id: &str,
    rush: RushTheme,
    cx: &Context<SpacesView>,
) -> Option<AnyElement> {
    let state = view.app_state.read(cx);
    let items = match &state.spaces.knowledge_promotions {
        Load::Ready(items) => open_promotions(items, space_id),
        Load::Failed(err) => return Some(note(err, rush.danger)),
        _ => return None,
    };
    if items.is_empty() {
        return None;
    }
    let cards = items.into_iter().map(|item| {
        let action = |name: &'static str, label: &'static str| {
            let id = item.id.clone();
            let reason = view.knowledge_reason.clone();
            let app_state = view.app_state.clone();
            secondary_button(SharedString::from(format!("promotion-{name}-{id}")))
                .label(label)
                .on_click(move |_, _, cx| {
                    let value = reason.read(cx).value().to_string();
                    app_state.update(cx, |state, cx| {
                        state.knowledge_promotion_action(id.clone(), name, value, cx)
                    });
                })
        };
        let pending = item.status == "pending";
        v_flex()
            .gap_2()
            .px_3()
            .py_2()
            .bg(rush.item)
            .child(
                div()
                    .text_size(TYPE_BODY)
                    .text_color(rush.text)
                    .child(item.text.clone()),
            )
            .child(
                div()
                    .text_size(TYPE_MICRO)
                    .text_color(rush.text_subtle)
                    .child(if pending {
                        "Waiting for review"
                    } else {
                        "Promoted to Knowledge"
                    }),
            )
            .children(item.evidence.iter().map(|evidence| {
                div()
                    .text_size(TYPE_SECONDARY)
                    .text_color(rush.text_subtle)
                    .child(format!(
                        "{}: {}",
                        crate::views::chat::presence::humanize_tool(&evidence.provenance),
                        evidence.content
                    ))
            }))
            .when(pending, |card| {
                card.child(
                    h_flex()
                        .gap_2()
                        .when(!item.evidence.is_empty(), |actions| {
                            actions.child(action("apply", "Promote to Knowledge"))
                        })
                        .child(action("reject", "Reject proposal")),
                )
                .when(item.evidence.is_empty(), |card| {
                    card.child(
                        div()
                            .text_size(TYPE_SECONDARY)
                            .text_color(rush.text_subtle)
                            .child("Evidence is unavailable; this proposal cannot be applied."),
                    )
                })
            })
            .when(!pending, |card| {
                card.child(h_flex().child(action("undo", "Undo promotion")))
            })
    });
    Some(
        v_flex()
            .gap_2()
            .child(section_heading("Proposals from Dreaming", rush))
            .child(Input::new(&view.knowledge_reason))
            .children(cards)
            .into_any_element(),
    )
}
