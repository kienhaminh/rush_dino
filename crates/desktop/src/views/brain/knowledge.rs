use super::BrainView;
use crate::models::spaces::Load;
use crate::theme::{RushTheme, TYPE_BODY, TYPE_SECONDARY, secondary_button};
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _,
};
use gpui_component::{
    h_flex,
    input::Input,
    menu::{ContextMenuExt as _, PopupMenuItem},
    v_flex,
};

pub(super) fn render(
    view: &BrainView,
    rush: RushTheme,
    window: &Window,
    cx: &Context<BrainView>,
) -> AnyElement {
    let state = view.app_state.read(cx);
    let padding = crate::theme::page_content_padding(window);
    let query = view.query.to_lowercase();
    let body = match &state.spaces.shared_knowledge {
        Load::Ready(pages) => {
            let rows: Vec<_> = pages
                .iter()
                .filter(|page| {
                    query.is_empty()
                        || format!("{} {} {}", page.title, page.path, page.snippet)
                            .to_lowercase()
                            .contains(&query)
                })
                .map(|page| {
                    let space = state
                        .spaces
                        .list
                        .iter()
                        .find(|space| space.id == page.space_id)
                        .map(|space| space.name.clone())
                        .unwrap_or_else(|| "Space".into());
                    let (id, path, revision) = (
                        page.space_id.clone(),
                        page.path.clone(),
                        page.revision.clone(),
                    );
                    let app_state = view.app_state.clone();
                    let unshare_state = view.app_state.clone();
                    let unshare_id = id.clone();
                    let unshare_path = path.clone();
                    v_flex()
                        .id(SharedString::from(format!(
                            "shared-knowledge-{}-{}",
                            id, path
                        )))
                        .px_3()
                        .py_2()
                        .bg(rush.item)
                        .hover(|row| row.bg(rush.item_raised))
                        .cursor_pointer()
                        .on_click(move |_, _, cx| {
                            app_state.update(cx, |state, cx| {
                                state.open_knowledge_revision(
                                    id.clone(),
                                    path.clone(),
                                    revision.clone(),
                                    cx,
                                )
                            })
                        })
                        .context_menu(move |menu, _, _| {
                            let state = unshare_state.clone();
                            let id = unshare_id.clone();
                            let path = unshare_path.clone();
                            menu.item(PopupMenuItem::new("Stop sharing").on_click(
                                move |_, _, cx| {
                                    state.update(cx, |state, cx| {
                                        state.unshare_knowledge(id.clone(), path.clone(), cx)
                                    });
                                },
                            ))
                        })
                        .child(
                            div()
                                .text_size(TYPE_BODY)
                                .text_color(rush.text)
                                .child(page.title.clone()),
                        )
                        .child(
                            div()
                                .text_size(TYPE_SECONDARY)
                                .text_color(rush.text_subtle)
                                .child(format!("{} · {}", space, page.path)),
                        )
                        .into_any_element()
                })
                .collect();
            if rows.is_empty() {
                div()
                    .text_color(rush.text_subtle)
                    .child("No shared Knowledge pages.")
                    .into_any_element()
            } else {
                v_flex().gap_1().children(rows).into_any_element()
            }
        }
        Load::Failed(err) => div()
            .text_color(rush.danger)
            .child(err.clone())
            .into_any_element(),
        _ => div()
            .text_color(rush.text_subtle)
            .child("Reading shared Knowledge…")
            .into_any_element(),
    };
    let promotions = match &state.spaces.knowledge_promotions {
        Load::Ready(items) => v_flex()
            .gap_2()
            .children(items.iter().map(|item| {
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
                let space = state
                    .spaces
                    .list
                    .iter()
                    .find(|space| space.id == item.space_id)
                    .map(|space| space.name.as_str())
                    .unwrap_or("Space");
                v_flex()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .bg(rush.item)
                    .child(div().text_size(TYPE_BODY).child(item.text.clone()))
                    .child(
                        div()
                            .text_size(TYPE_SECONDARY)
                            .text_color(rush.text_subtle)
                            .child(format!(
                                "{} · {}",
                                space,
                                crate::views::chat::presence::humanize_tool(&item.status)
                            )),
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
                    .when_some(item.reason.clone(), |row, reason| {
                        row.child(div().text_size(TYPE_SECONDARY).child(reason))
                    })
                    .when(item.status == "pending", |row| {
                        row.child(
                            h_flex()
                                .gap_2()
                                .when(!item.evidence.is_empty(), |actions| {
                                    actions.child(action("apply", "Promote to Knowledge"))
                                })
                                .child(action("reject", "Reject proposal")),
                        )
                        .when(item.evidence.is_empty(), |row| {
                            row.child(
                                div()
                                    .text_size(TYPE_SECONDARY)
                                    .text_color(rush.text_subtle)
                                    .child(
                                        "Evidence is unavailable; this proposal cannot be applied.",
                                    ),
                            )
                        })
                    })
                    .when(item.status == "applied", |row| {
                        row.child(action("undo", "Undo promotion"))
                    })
            }))
            .into_any_element(),
        Load::Failed(err) => div()
            .text_color(rush.danger)
            .child(err.clone())
            .into_any_element(),
        _ => div()
            .text_color(rush.text_subtle)
            .child("Reading proposals…")
            .into_any_element(),
    };
    div()
        .id("brain-knowledge-list")
        .size_full()
        .overflow_y_scroll()
        .px(padding)
        .pb(padding)
        .child(
            v_flex()
                .gap_4()
                .child(body)
                .child(div().text_size(TYPE_BODY).child("Knowledge proposals"))
                .child(Input::new(&view.knowledge_reason))
                .when_some(state.spaces.action_error.clone(), |row, error| {
                    row.child(div().text_color(rush.danger).child(error))
                })
                .child(promotions),
        )
        .into_any_element()
}
