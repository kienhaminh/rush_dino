use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, Icon, IconName, Sizable as _,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    h_flex,
    scroll::ScrollableElement as _,
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use crate::theme::{
    ActiveRushTheme as _, RADIUS_LG, RADIUS_PILL, RushTheme, TYPE_HEADLINE, TYPE_MICRO,
    TYPE_SECONDARY,
};
use crate::views::chat::avatar::render_bot_avatar;
use crate::views::chat::helpers::normalize_thinking_level;
use crate::views::chat::view::ChatView;

/// Right `280px` `About <Bot>` inspector column matching `ChatInspector.tsx` (`step_4_shot_1.png`).
pub fn render_inspector(
    view: &ChatView,
    _window: &mut Window,
    cx: &mut Context<ChatView>,
) -> Option<AnyElement> {
    if !view.inspector_open() {
        return None;
    }

    let rush = *cx.rush_theme();
    let app_state = view.app_state().read(cx);
    let active_bot_id = app_state
        .active_bot_id
        .as_deref()
        .unwrap_or("main")
        .to_owned();
    let agent = app_state
        .agents
        .iter()
        .find(|a| a.id == active_bot_id)
        .cloned();

    let bot_name = agent
        .as_ref()
        .map(|a| a.name.clone())
        .unwrap_or_else(|| {
            if active_bot_id == "main" {
                "Dino".to_owned()
            } else {
                active_bot_id.clone()
            }
        });
    let is_main = active_bot_id == "main";
    let description = agent
        .as_ref()
        .map(|a| a.description.trim().to_owned())
        .filter(|s| !s.is_empty());
    let model_label = agent
        .as_ref()
        .and_then(|a| {
            a.model
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .or(a.resolved_model.as_deref().filter(|s| !s.trim().is_empty()))
                .or(a.model_tier.as_deref().filter(|s| !s.trim().is_empty()))
        })
        .unwrap_or("Auto")
        .to_owned();
    let effort_label = agent
        .as_ref()
        .and_then(|a| a.effort.as_deref())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Default")
        .to_owned();
    let thinking_label = normalize_thinking_level(&app_state.thinking_level);
    let space_tag = agent.as_ref().and_then(|a| {
        a.space_id.as_ref().map(|sid| {
            if a.space_lead {
                format!("Space Lead · {sid}")
            } else {
                format!("Space · {sid}")
            }
        })
    });
    let pending_tasks = app_state.conversations.len();

    let close_variant = ButtonCustomVariant::new(cx)
        .color(rush.fill)
        .foreground(rush.text_muted)
        .hover(rush.selection)
        .active(rush.selection);

    let secondary_variant = ButtonCustomVariant::new(cx)
        .color(rush.surface)
        .foreground(rush.text)
        .hover(rush.fill)
        .active(rush.selection);

    let danger_variant = ButtonCustomVariant::new(cx)
        .color(rush.danger_surface)
        .foreground(rush.danger)
        .hover(rush.danger_surface.blend(rush.danger.alpha(0.16)))
        .active(rush.danger_surface.blend(rush.danger.alpha(0.24)));

    let can_delete = agent
        .as_ref()
        .is_some_and(|a| a.id != "main" && a.space_owner.is_none());

    Some(
        v_flex()
            .w(px(280.0))
            .h_full()
            .flex_shrink_0()
            .bg(rush.canvas)
            .border_l_1()
            .border_color(rush.hair)
            .child(
                h_flex()
                    .w_full()
                    .h(px(44.0))
                    .px_3()
                    .items_center()
                    .justify_end()
                    .child(
                        Button::new("chat-inspector-close")
                            .custom(close_variant)
                            .w(px(28.0))
                            .h(px(28.0))
                            .p_0()
                            .rounded(RADIUS_PILL)
                            .tooltip("Close inspector")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_inspector(cx);
                            }))
                            .child(Icon::new(IconName::Close).size(px(14.0))),
                    ),
            )
            .child(
                div().flex_1().min_h_0().w_full().child(
                    v_flex()
                        .id("chat-inspector-scroll")
                        .w_full()
                        .px_4()
                        .pb_5()
                        .gap_4()
                        .overflow_y_scrollbar()
                        .child(
                            v_flex()
                                .w_full()
                                .items_center()
                                .gap_2()
                                .pb_1()
                                .child(render_bot_avatar(agent.as_ref(), &active_bot_id, 48.0, cx))
                                .child(
                                    div()
                                        .text_size(TYPE_HEADLINE)
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rush.text)
                                        .child(bot_name),
                                )
                                .when_some(space_tag, |this, tag| {
                                    this.child(
                                        div()
                                            .px_2()
                                            .py_0p5()
                                            .rounded(RADIUS_PILL)
                                            .bg(rush.accent_surface)
                                            .text_size(TYPE_MICRO)
                                            .text_color(rush.accent_text)
                                            .child(tag),
                                    )
                                }),
                        )
                        .when_some(description, |this, desc| {
                            this.child(inspector_section(
                                "About",
                                v_flex().p_3().rounded(RADIUS_LG).bg(rush.item).child(
                                    div()
                                        .text_size(TYPE_SECONDARY)
                                        .text_color(rush.text_muted)
                                        .child(desc),
                                ),
                                rush,
                            ))
                        })
                        .child(inspector_section(
                            "Setup",
                            v_flex()
                                .rounded(RADIUS_LG)
                                .bg(rush.item)
                                .child(setup_row("Model", model_label, rush, false))
                                .child(div().w_full().h(px(1.0)).bg(rush.hair))
                                .child(setup_row("Effort", effort_label, rush, false))
                                .child(div().w_full().h(px(1.0)).bg(rush.hair))
                                .child(
                                    div()
                                        .id("inspector-thinking-cycle")
                                        .cursor_pointer()
                                        .hover(|s| s.bg(rush.fill))
                                        .rounded_b(RADIUS_LG)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.cycle_thinking_level(cx);
                                        }))
                                        .child(setup_row(
                                            "Thinking",
                                            capitalize_word(thinking_label),
                                            rush,
                                            true,
                                        )),
                                ),
                            rush,
                        ))
                        .child(inspector_section(
                            "Workspace",
                            v_flex()
                                .rounded(RADIUS_LG)
                                .bg(rush.item)
                                .child(
                                    div()
                                        .id("inspector-new-chat")
                                        .px_3p5()
                                        .py_2p5()
                                        .rounded_t(RADIUS_LG)
                                        .cursor_pointer()
                                        .hover(|s| s.bg(rush.fill))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.create_new_chat(cx);
                                        }))
                                        .child(
                                            h_flex()
                                                .items_center()
                                                .justify_between()
                                                .child(
                                                    h_flex()
                                                        .items_center()
                                                        .gap_2()
                                                        .child(
                                                            Icon::new(KitIcon::MessageSquarePlus)
                                                                .size(px(15.0))
                                                                .text_color(rush.icon),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(TYPE_SECONDARY)
                                                                .text_color(rush.text)
                                                                .child("New conversation"),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(TYPE_MICRO)
                                                        .text_color(rush.text_subtle)
                                                        .child(format!("{pending_tasks}")),
                                                ),
                                        ),
                                )
                                .child(div().w_full().h(px(1.0)).bg(rush.hair))
                                .child(
                                    div()
                                        .id("inspector-compact-chat")
                                        .px_3p5()
                                        .py_2p5()
                                        .rounded_b(RADIUS_LG)
                                        .cursor_pointer()
                                        .hover(|s| s.bg(rush.fill))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.compact_active_conversation(cx);
                                        }))
                                        .child(
                                            h_flex()
                                                .items_center()
                                                .justify_between()
                                                .child(
                                                    h_flex()
                                                        .items_center()
                                                        .gap_2()
                                                        .child(
                                                            Icon::new(IconName::Minimize)
                                                                .size(px(15.0))
                                                                .text_color(rush.icon),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(TYPE_SECONDARY)
                                                                .text_color(rush.text)
                                                                .child("Compact context"),
                                                        ),
                                                ),
                                        ),
                                ),
                            rush,
                        ))
                        .when(!is_main && agent.is_some(), |this| {
                            let agent_for_edit = agent.clone().unwrap();
                            let delete_id = agent_for_edit.id.clone();
                            this.child(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        Button::new("inspector-edit-bot")
                                            .custom(secondary_variant)
                                            .flex_1()
                                            .small()
                                            .label("Edit bot")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.open_edit_bot_editor(
                                                    &agent_for_edit,
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    )
                                    .when(can_delete, |this| {
                                        this.child(
                                            Button::new("inspector-delete-bot")
                                                .custom(danger_variant)
                                                .small()
                                                .disabled(view.deleting_bot())
                                                .label(if view.deleting_bot() {
                                                    "Deleting…"
                                                } else {
                                                    "Delete"
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.delete_bot(delete_id.clone(), cx);
                                                })),
                                        )
                                    }),
                            )
                        }),
                ),
            )
            .into_any_element(),
    )
}

fn inspector_section(label: &'static str, body: impl IntoElement, rush: RushTheme) -> AnyElement {
    v_flex()
        .w_full()
        .gap_1p5()
        .child(
            div()
                .px_0p5()
                .text_size(TYPE_MICRO)
                .text_color(rush.text_subtle)
                .child(label),
        )
        .child(body)
        .into_any_element()
}

fn setup_row(
    label: &'static str,
    value: String,
    rush: RushTheme,
    interactive: bool,
) -> AnyElement {
    h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap_2()
        .px_3p5()
        .py_2p5()
        .child(
            div()
                .text_size(TYPE_SECONDARY)
                .text_color(rush.text)
                .child(label),
        )
        .child(
            h_flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .truncate()
                        .text_size(TYPE_SECONDARY)
                        .text_color(rush.text_muted)
                        .child(value),
                )
                .when(interactive, |this| {
                    this.child(
                        Icon::new(IconName::ChevronDown)
                            .size(px(12.0))
                            .text_color(rush.icon),
                    )
                }),
        )
        .into_any_element()
}

fn capitalize_word(value: &str) -> String {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => String::new(),
    }
}
