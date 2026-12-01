use gpui::{
    AnyElement, Context, IntoElement, ParentElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, Icon, IconName,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::Textarea,
    v_flex,
};

use crate::models::ConversationRun;
use crate::theme::{
    ActiveRushTheme as _, COLUMN_MAX_WIDTH, RADIUS_LG, RADIUS_PILL, RADIUS_SM, TYPE_BODY,
    TYPE_SECONDARY, destructive_button, ghost_button, icon_button, segmented_control,
};
use crate::views::chat::helpers::{THINKING_LEVELS, normalize_thinking_level};
use crate::views::chat::view::ChatView;

/// Composer icon buttons: DESIGN default control height.
const COMPOSER_BUTTON: f32 = 28.0;

/// Centred composer matching `web/src/features/chat/Composer.tsx` and DESIGN.md: `surface` +
/// `hairStrong` ring, `lg` corners, single row that grows when multiline. `+` options button
/// left, borderless `Textarea` middle, Stop and the pill Send button right.
pub fn render_composer(
    view: &ChatView,
    _window: &mut Window,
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
    let current_thinking: &'static str = normalize_thinking_level(&app_state.thinking_level);

    let text_non_empty = !view.composer_input().read(cx).value().trim().is_empty();
    let can_send = server_ready && text_non_empty;
    let view_entity = cx.entity();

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
                            .rounded(RADIUS_LG)
                            .bg(rush.item)
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_size(TYPE_SECONDARY)
                                            .text_color(rush.text_subtle)
                                            .child("Thinking"),
                                    )
                                    .child(segmented_control(
                                        "thinking-level",
                                        &THINKING_LEVELS,
                                        current_thinking,
                                        &rush,
                                        move |level: &'static str, _window, cx| {
                                            view_entity.update(cx, |this, cx| {
                                                this.set_thinking_level(level.to_owned(), cx);
                                            });
                                        },
                                    )),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        ghost_button("chat-menu-new-chat")
                                            .icon(IconName::Plus)
                                            .label("New chat")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.create_new_chat(cx);
                                            })),
                                    )
                                    .child(
                                        ghost_button("chat-compact")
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
                        .min_h(px(44.0))
                        .items_end()
                        .gap_2()
                        .px_2()
                        .py_1()
                        .rounded(RADIUS_LG)
                        .bg(rush.surface)
                        .border_1()
                        .border_color(rush.hair2)
                        .child(
                            div().pb_1().child(
                                icon_button("chat-composer-menu")
                                    .w(px(COMPOSER_BUTTON))
                                    .h(px(COMPOSER_BUTTON))
                                    .p_0()
                                    .rounded(RADIUS_SM)
                                    .tooltip("Show chat options")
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
                                div().pb_1().child(
                                    destructive_button("chat-abort")
                                        .w(px(COMPOSER_BUTTON))
                                        .h(px(COMPOSER_BUTTON))
                                        .p_0()
                                        .rounded(RADIUS_PILL)
                                        .tooltip("Stop run")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.abort_active_run(cx);
                                        }))
                                        .child(Icon::new(IconName::Square).size(px(14.0))),
                                ),
                            )
                        })
                        .child(
                            div().pb_1().child(
                                Button::new("chat-send")
                                    .primary()
                                    .w(px(COMPOSER_BUTTON))
                                    .h(px(COMPOSER_BUTTON))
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
