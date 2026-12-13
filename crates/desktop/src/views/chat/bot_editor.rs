use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, Icon, IconName, h_flex, input::Input, scroll::ScrollableElement as _, v_flex,
};

use crate::theme::{
    ActiveRushTheme as _, BOT_AVATAR_COLORS, RADIUS_LG, RADIUS_MD, RushTheme, TYPE_MICRO,
    TYPE_SECONDARY, backdrop_entrance, field_control, ghost_button, icon_button, primary_button,
    surface_entrance, toolbar_title,
};
use crate::views::chat::view::ChatView;

/// Name and optional portrait for a new bot. Enter in Name or Create bot saves.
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

    let current = editor
        .avatar
        .unwrap_or_else(|| super::avatar::resolve_bot_avatar("new-bot", None));
    let mut shapes = v_flex().gap_1();
    for (row_index, row) in super::avatar::BotAvatarShape::ALL.chunks(4).enumerate() {
        let mut line = h_flex().gap_1();
        for (column, &shape) in row.iter().enumerate() {
            let mut preview = current;
            preview.shape = shape;
            line = line.child(
                ghost_button(("new-bot-shape", row_index * 4 + column))
                    .w(px(72.0))
                    .h(px(52.0))
                    .px_0()
                    .rounded(RADIUS_MD)
                    .when(
                        editor.avatar.is_some_and(|avatar| avatar.shape == shape),
                        |button| button.border_1().border_color(rush.accent),
                    )
                    .disabled(editor.saving)
                    .tooltip(shape.name())
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.choose_bot_avatar_shape(shape, cx)),
                    )
                    .child(super::avatar::render_avatar_preview(preview, 46.0, cx)),
            );
        }
        shapes = shapes.child(line);
    }
    let mut colors = v_flex().gap_1();
    for (row_index, row) in BOT_AVATAR_COLORS.chunks(8).enumerate() {
        let mut line = h_flex().gap_1();
        for (column, color) in row.iter().enumerate() {
            let mut preview = current;
            preview.color = color;
            line = line.child(
                ghost_button(("new-bot-color", row_index * 8 + column))
                    .w(px(34.0))
                    .h(px(36.0))
                    .px_0()
                    .rounded(RADIUS_MD)
                    .when(
                        editor
                            .avatar
                            .is_some_and(|avatar| avatar.color.id == color.id),
                        |button| button.border_1().border_color(rush.accent),
                    )
                    .disabled(editor.saving)
                    .tooltip(color.id)
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.choose_bot_avatar_color(color, cx)),
                    )
                    .child(super::avatar::render_avatar_preview(preview, 30.0, cx)),
            );
        }
        colors = colors.child(line);
    }
    let form = v_flex()
        .id("bot-editor-body")
        .w_full()
        .flex_1()
        .min_h_0()
        .gap_3()
        .overflow_y_scrollbar()
        .child(form_row(
            "Name",
            field_control(Input::new(&editor.name_input)).disabled(editor.saving),
            rush,
        ))
        .child(
            div()
                .text_size(TYPE_SECONDARY)
                .text_color(rush.text_muted)
                .child("Set the bot’s role, sources and boundaries in chat."),
        )
        .child(
            div()
                .text_size(TYPE_SECONDARY)
                .text_color(rush.text)
                .child("Choose a look"),
        )
        .child(
            div()
                .text_size(TYPE_MICRO)
                .text_color(rush.text_muted)
                .child("Optional — we’ll choose one if you skip this."),
        )
        .child(shapes)
        .child(
            div()
                .text_size(TYPE_SECONDARY)
                .text_color(rush.text)
                .child("Skin color"),
        )
        .child(colors);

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
