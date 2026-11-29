use gpui::{
    AnyElement, Context, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, Icon, IconName, Sizable as _,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    h_flex,
    input::Textarea,
    v_flex,
};

use crate::models::ConversationRun;
use crate::theme::{
    ActiveRushTheme as _, COLUMN_MAX_WIDTH, RADIUS_CONTROL_SM, RADIUS_MD, RADIUS_PILL,
    RADIUS_TRACK, TYPE_BODY, TYPE_MICRO,
};
use crate::views::chat::helpers::{
    THINKING_LEVELS, active_bot_option, build_bot_options, normalize_thinking_level,
};
use crate::views::chat::view::ChatView;

/// Sleek centered full-pill composer matching `web/src/features/chat/Composer.tsx`:
/// `+` action button left, borderless `Textarea` middle, and circular solid Send/Stop button right.
pub fn render_composer(
    view: &ChatView,
    window: &mut Window,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let rush = *cx.rush_theme();
    let app_state = view.app_state().read(cx);
    let server_ready = app_state.server_status.is_ready();
    let is_active_run = app_state
        .conversation_state
        .as_ref()
        .and_then(|s| s.active_run.as_ref())
        .is_some_and(ConversationRun::is_active);
    let has_messages = !app_state.messages.is_empty();
    let current_thinking = normalize_thinking_level(&app_state.thinking_level);
    let bot_options = build_bot_options(&app_state.agents);
    let active_bot = active_bot_option(&bot_options, app_state.active_bot_id.as_deref());
    let _bot_name = active_bot.name.as_str();

    let text_non_empty = !view.composer_input().read(cx).value().trim().is_empty();
    let can_send = server_ready && text_non_empty;
    let is_focused = view
        .composer_input()
        .read(cx)
        .focus_handle(cx)
        .is_focused(window);

    let plus_variant = ButtonCustomVariant::new(cx)
        .color(gpui::transparent_black())
        .foreground(rush.text_muted)
        .hover(rush.fill)
        .active(rush.selection);

    let abort_variant = ButtonCustomVariant::new(cx)
        .color(rush.danger_surface)
        .foreground(rush.danger)
        .hover(rush.danger_surface.blend(rush.danger.alpha(0.18)))
        .active(rush.danger_surface.blend(rush.danger.alpha(0.28)));

    v_flex()
        .w_full()
        .flex_shrink_0()
        .items_center()
        .px_6()
        .pt_2()
        .pb_4()
        .child(
            v_flex()
                .w_full()
                .max_w(COLUMN_MAX_WIDTH)
                .gap_2()
                .when(view.composer_menu_open(), |this| {
                    this.child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .px_3()
                            .py_2()
                            .rounded(RADIUS_MD)
                            .bg(rush.item)
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_size(TYPE_MICRO)
                                            .text_color(rush.text_subtle)
                                            .child("Thinking"),
                                    )
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap_0p5()
                                            .p(px(2.0))
                                            .rounded(RADIUS_TRACK)
                                            .bg(rush.fill)
                                            .children(THINKING_LEVELS.iter().map(
                                                |(value, label)| {
                                                    let selected = *value == current_thinking;
                                                    let target = (*value).to_owned();
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "thinking-level-{value}"
                                                        )))
                                                        .px_2()
                                                        .py(px(2.0))
                                                        .rounded(RADIUS_CONTROL_SM)
                                                        .cursor_pointer()
                                                        .bg(if selected {
                                                            rush.surface
                                                        } else {
                                                            gpui::transparent_black()
                                                        })
                                                        .text_size(TYPE_MICRO)
                                                        .text_color(if selected {
                                                            rush.text
                                                        } else {
                                                            rush.text_muted
                                                        })
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.set_thinking_level(
                                                                    target.clone(),
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                        .child(*label)
                                                },
                                            )),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        Button::new("chat-menu-new-chat")
                                            .custom(plus_variant)
                                            .small()
                                            .label("New chat")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.create_new_chat(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("chat-compact")
                                            .custom(plus_variant)
                                            .small()
                                            .icon(IconName::Minimize)
                                            .label("Compact")
                                            .loading(view.compacting())
                                            .disabled(
                                                !server_ready
                                                    || !has_messages
                                                    || is_active_run
                                                    || view.compacting(),
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.compact_active_conversation(cx);
                                            })),
                                    ),
                            ),
                    )
                })
                .child(
                    h_flex()
                        .w_full()
                        .min_h(px(46.0))
                        .items_end()
                        .gap_2()
                        .px_2p5()
                        .py_1p5()
                        .rounded(px(23.0))
                        .bg(rush.surface)
                        .border_1()
                        .border_color(if is_focused {
                            rush.hair3
                        } else {
                            rush.hair2
                        })
                        .child(
                            div().pb(px(1.0)).child(
                                Button::new("chat-composer-menu")
                                    .custom(plus_variant)
                                    .w(px(30.0))
                                    .h(px(30.0))
                                    .p_0()
                                    .rounded(RADIUS_PILL)
                                    .tooltip("Options")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_composer_menu(cx);
                                    }))
                                    .child(Icon::new(IconName::Plus).size(px(16.0))),
                            ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .pb(px(2.0))
                                .text_size(TYPE_BODY)
                                .text_color(rush.text)
                                .child(
                                    Textarea::new(view.composer_input())
                                        .appearance(false)
                                        .bordered(false),
                                ),
                        )
                        .when(is_active_run, |this| {
                            this.child(
                                div().pb(px(1.0)).child(
                                    Button::new("chat-abort")
                                        .custom(abort_variant)
                                        .w(px(30.0))
                                        .h(px(30.0))
                                        .p_0()
                                        .rounded(RADIUS_PILL)
                                        .tooltip("Stop")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.abort_active_run(cx);
                                        }))
                                        .child(Icon::new(IconName::Square).size(px(13.0))),
                                ),
                            )
                        })
                        .child(
                            div().pb(px(1.0)).child(
                                Button::new("chat-send")
                                    .primary()
                                    .w(px(30.0))
                                    .h(px(30.0))
                                    .p_0()
                                    .rounded(RADIUS_PILL)
                                    .tooltip(if is_active_run { "Steer" } else { "Send" })
                                    .disabled(!can_send)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.submit_composer(window, cx);
                                    }))
                                    .child(Icon::new(IconName::ArrowUp).size(px(16.0))),
                            ),
                        ),
                ),
        )
        .into_any_element()
}
