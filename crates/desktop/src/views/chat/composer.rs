use gpui::{
    AnyElement, Context, IntoElement, ParentElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, Icon, IconName,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    h_flex,
    input::Textarea,
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use crate::client::dictation::DictationPhase;
use crate::models::ConversationRun;
use crate::theme::{
    ActiveRushTheme as _, COLUMN_MAX_WIDTH, RADIUS_LG, RADIUS_PILL, RADIUS_SM, TYPE_BODY,
    TYPE_SECONDARY, destructive_button, ghost_button, icon_button,
};
use crate::views::chat::avatar::bot_accent;
use crate::views::chat::view::ChatView;

/// Composer icon buttons: DESIGN default control height.
const COMPOSER_BUTTON: f32 = 28.0;

/// Centred composer per DESIGN.md: `surface` +
/// `hairStrong` ring, `lg` corners, single row that grows when multiline. Borderless `Textarea`
/// on the left, dictation and the pill Send button on the right.
pub fn render_composer(
    view: &ChatView,
    _window: &mut Window,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let rush = *cx.rush_theme();
    let app_state = view.app_state().read(cx);
    let server_ready = app_state.server_status.is_ready();
    let active_bot_id = app_state.active_bot_id.as_deref().unwrap_or("main");
    let is_main = active_bot_id == "main";
    // The send button wears the color of the bot it sends to.
    let accent = bot_accent(
        app_state.agents.iter().find(|a| a.id == active_bot_id),
        active_bot_id,
        rush.is_dark,
    );
    let is_active_run = is_main
        && app_state
            .conversation_state
            .as_ref()
            .and_then(|s| s.active_run.as_ref())
            .is_some_and(ConversationRun::is_active);
    let dictation_phase = view.dictation_phase();
    let dictation_error = view.dictation_error().map(str::to_owned);

    let text_non_empty = view.composer_has_text();
    let can_send = server_ready && text_non_empty && !dictation_phase.is_active();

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
                .when_some(dictation_error, |this, message| {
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
                                    .flex_1()
                                    .min_w_0()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        Icon::new(IconName::CircleAlert)
                                            .size(px(14.0))
                                            .text_color(rush.danger),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(TYPE_SECONDARY)
                                            .text_color(rush.text_subtle)
                                            .child(message),
                                    ),
                            )
                            .child(
                                icon_button("chat-dictation-dismiss")
                                    .w(px(COMPOSER_BUTTON))
                                    .h(px(COMPOSER_BUTTON))
                                    .p_0()
                                    .rounded(RADIUS_SM)
                                    .tooltip("Dismiss")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.dismiss_dictation_error(cx);
                                    }))
                                    .child(Icon::new(IconName::Close).size(px(14.0))),
                            ),
                    )
                })
                .when(dictation_phase.is_active(), |this| {
                    let dot_color = if dictation_phase == DictationPhase::Listening {
                        rush.danger
                    } else {
                        rush.text_subtle
                    };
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
                                    .child(div().w(px(8.0)).h(px(8.0)).rounded_full().bg(dot_color))
                                    .child(
                                        div()
                                            .text_size(TYPE_SECONDARY)
                                            .text_color(rush.text_subtle)
                                            .child(dictation_phase.label()),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_1()
                                    .when(dictation_phase == DictationPhase::Listening, |row| {
                                        row.child(
                                            ghost_button("chat-dictation-stop")
                                                .label("Stop")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.stop_dictation(cx);
                                                })),
                                        )
                                    })
                                    .child(
                                        ghost_button("chat-dictation-cancel")
                                            .label("Cancel")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.cancel_dictation(cx);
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
                        .pl_3()
                        .pr_2()
                        .py_1()
                        .rounded(RADIUS_LG)
                        .bg(rush.surface)
                        .border_1()
                        .border_color(rush.hair2)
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
                        .child(
                            div().pb_1().child({
                                let (button, icon, radius, tooltip, disabled, loading) =
                                    match dictation_phase {
                                        DictationPhase::Listening => (
                                            destructive_button("chat-dictate"),
                                            Icon::new(KitIcon::MicOff).size(px(15.0)),
                                            RADIUS_PILL,
                                            "Stop dictation",
                                            false,
                                            false,
                                        ),
                                        DictationPhase::Checking
                                        | DictationPhase::Connecting
                                        | DictationPhase::Finalizing => (
                                            icon_button("chat-dictate"),
                                            Icon::new(KitIcon::Mic).size(px(16.0)),
                                            RADIUS_SM,
                                            "Cancel dictation",
                                            dictation_phase == DictationPhase::Finalizing,
                                            true,
                                        ),
                                        DictationPhase::Idle => (
                                            icon_button("chat-dictate"),
                                            Icon::new(KitIcon::Mic).size(px(16.0)),
                                            RADIUS_SM,
                                            "Dictate",
                                            !server_ready,
                                            false,
                                        ),
                                    };
                                button
                                    .w(px(COMPOSER_BUTTON))
                                    .h(px(COMPOSER_BUTTON))
                                    .p_0()
                                    .rounded(radius)
                                    .loading(loading)
                                    .disabled(disabled)
                                    .tooltip(tooltip)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.toggle_dictation(window, cx);
                                    }))
                                    .child(icon)
                            }),
                        )
                        .child(
                            div().pb_1().child(
                                Button::new("chat-send")
                                    .custom(
                                        ButtonCustomVariant::new(cx)
                                            .color(accent.fill)
                                            .foreground(accent.on_fill)
                                            .hover(accent.fill.opacity(0.88))
                                            .active(accent.fill.opacity(0.76)),
                                    )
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
