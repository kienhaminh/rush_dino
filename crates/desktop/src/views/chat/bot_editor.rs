use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, Icon, IconName, h_flex, input::Input, scroll::ScrollableElement as _, v_flex,
};

use crate::theme::{
    ActiveRushTheme as _, RADIUS_LG, RushTheme, TYPE_MICRO, TYPE_SECONDARY, backdrop_entrance,
    field_area, field_control, icon_button, primary_button, surface_entrance, toolbar_title,
};
use crate::views::chat::view::ChatView;

/// The New bot dialog: the same 420px raised sheet, toolbar title and corner × as the app's other
/// small dialogs, with labels in a column beside their fields so the form reads as three lines.
/// ×, Escape and the backdrop cancel; Enter in Name or Create bot saves.
pub fn render_bot_editor_overlay(
    view: &ChatView,
    _window: &mut Window,
    cx: &mut Context<ChatView>,
) -> Option<AnyElement> {
    let editor = view.bot_editor()?;
    let rush = *cx.rush_theme();

    let header = h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap_3()
        .child(toolbar_title(div()).truncate().child("New bot"))
        .child(
            icon_button("bot-editor-close")
                .icon(IconName::Close)
                .tooltip("Close")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.close_bot_editor(cx);
                })),
        );

    let form = v_flex()
        .id("bot-editor-body")
        .w_full()
        .flex_1()
        .min_h_0()
        .gap_3()
        .overflow_y_scrollbar()
        .child(form_row(
            "Name",
            field_control(Input::new(&editor.name_input)),
            rush,
        ))
        .child(form_row(
            "What it does",
            field_control(Input::new(&editor.description_input)),
            rush,
        ))
        .child(form_row(
            "Personality",
            field_area(&editor.system_prompt_input),
            rush,
        ));

    // The footer keeps a save error beside the button that will retry it.
    let footer = h_flex()
        .w_full()
        .flex_shrink_0()
        .items_center()
        .gap_3()
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap_1p5()
                .items_center()
                .when_some(editor.error.clone(), |this, err| {
                    this.child(
                        Icon::new(IconName::CircleX)
                            .size(px(14.0))
                            .flex_shrink_0()
                            .text_color(rush.danger),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .text_size(TYPE_MICRO)
                            .line_height(px(16.0))
                            .text_color(rush.danger)
                            .child(err),
                    )
                }),
        )
        .child(
            primary_button("bot-editor-save")
                .loading(editor.saving)
                .disabled(editor.saving)
                .label("Create bot")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.save_bot_editor(cx);
                })),
        );

    Some(backdrop_entrance(
        "bot-editor-backdrop-enter",
        div()
            .id("bot-editor-backdrop")
            .absolute()
            .inset_0()
            .bg(rush.chrome.alpha(0.65))
            .flex()
            .items_center()
            .justify_center()
            .p_6()
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_bot_editor(cx);
            }))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.close_bot_editor(cx);
                }
            }))
            .child(surface_entrance(
                "bot-editor-modal-enter",
                v_flex()
                    .id("bot-editor-modal")
                    .w(px(BOT_EDITOR_WIDTH))
                    .max_h_full()
                    .px_5()
                    .py_4()
                    .gap_4()
                    .rounded(RADIUS_LG)
                    .bg(rush.raised)
                    .shadow(rush.shadow_float())
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(header)
                    .child(form)
                    .child(footer),
            )),
    ))
}

/// Same width as the app's other small dialogs (Telegram).
const BOT_EDITOR_WIDTH: f32 = 420.0;
/// Fits the longest label ("What it does") with room to spare.
const FORM_LABEL_WIDTH: f32 = 88.0;

/// A label in its own column, on the first text line of the field beside it.
fn form_row(label: &'static str, input: impl IntoElement, rush: RushTheme) -> AnyElement {
    h_flex()
        .w_full()
        .items_start()
        .gap_3()
        .child(
            div()
                .w(px(FORM_LABEL_WIDTH))
                .flex_shrink_0()
                // Centres the 18px line on a 28px single-line field.
                .pt(px(5.0))
                .text_size(TYPE_SECONDARY)
                .line_height(px(18.0))
                .text_color(rush.text_muted)
                .child(label),
        )
        .child(div().flex_1().min_w_0().child(input))
        .into_any_element()
}
