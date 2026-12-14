use gpui::{
    App, Context, Entity, ParentElement as _, Styled as _, Window, prelude::FluentBuilder as _, px,
};
use gpui_component::{Disableable as _, WindowExt as _, h_flex, input::Input, v_flex};

use crate::theme::{
    ActiveRushTheme as _, BOT_AVATAR_COLORS, DialogWidth, RADIUS_MD, RushTheme, dialog_footer,
    dialog_frame, dialog_title, error_line, field_control, field_invalid, form_field, ghost_button,
    note, primary_button,
};
use crate::views::chat::view::ChatView;

impl ChatView {
    /// Opens or closes the New bot dialog to match the editor state. Runs every render; the
    /// change waits until the frame is drawn.
    pub(crate) fn sync_bot_editor_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = self.bot_editor().is_some();
        if wanted && !self.bot_editor_dialog_open {
            self.bot_editor_dialog_open = true;
            let view = cx.entity();
            cx.defer_in(window, move |_, window, cx| {
                open_bot_editor_dialog(view, window, cx)
            });
        } else if !wanted && self.bot_editor_dialog_open {
            self.bot_editor_dialog_open = false;
            cx.defer_in(window, |_, window, cx| window.close_dialog(cx));
        }
    }
}

/// The New bot dialog: the shared dialog at the medium width, with labels above their fields.
/// ×, Cancel, Escape and the backdrop cancel; Enter in Name or Create bot saves.
fn open_bot_editor_dialog(view: Entity<ChatView>, window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, move |dialog, _, cx| {
        let rush = *cx.rush_theme();
        let Some(editor) = view.read(cx).bot_editor() else {
            return dialog;
        };
        let saving = editor.saving;
        let form = v_flex()
            .w_full()
            .gap_3()
            .child(
                v_flex()
                    .w_full()
                    .gap_1p5()
                    .child(form_field(
                        "Name",
                        field_invalid(
                            field_control(Input::new(&editor.name_input)).disabled(saving),
                            editor.name_invalid,
                            &rush,
                        ),
                        &rush,
                    ))
                    .child(note(
                        "Set the bot’s role, sources and boundaries in chat.",
                        &rush,
                    )),
            )
            .child(form_field(
                "Choose a look",
                v_flex()
                    .gap_1p5()
                    .child(note("Optional — we’ll choose one if you skip this.", &rush))
                    .child(shape_picker(&view, &rush, cx)),
                &rush,
            ))
            .child(form_field(
                "Skin color",
                color_picker(&view, &rush, cx),
                &rush,
            ))
            .when_some(editor.error.clone(), |form, err| {
                form.child(error_line(&err, &rush))
            });
        let (cancel, save, enter, guard, closed) = (
            view.clone(),
            view.clone(),
            view.clone(),
            view.clone(),
            view.clone(),
        );
        dialog_frame(
            dialog.title(dialog_title("New bot")),
            DialogWidth::Medium,
            cx,
        )
        .child(form)
        .footer(
            dialog_footer()
                .child(
                    ghost_button("bot-editor-cancel")
                        .label("Cancel")
                        .disabled(saving)
                        .on_click(move |_, _, cx| {
                            cancel.update(cx, |this, cx| this.close_bot_editor(cx))
                        }),
                )
                .child(
                    primary_button("bot-editor-save")
                        .loading(saving)
                        .disabled(saving)
                        .label("Create bot")
                        .on_click(move |_, _, cx| {
                            save.update(cx, |this, cx| this.save_bot_editor(cx))
                        }),
                ),
        )
        .close_button(!saving)
        // Return creates the bot, or says why it cannot; it never closes the dialog itself.
        .on_ok(move |_, _, cx| {
            enter.update(cx, |this, cx| this.save_bot_editor(cx));
            false
        })
        // A save in flight keeps the dialog open, so its answer is never lost.
        .on_cancel(move |_, _, cx| {
            guard
                .read(cx)
                .bot_editor()
                .is_none_or(|editor| !editor.saving)
        })
        .on_close(move |_, _, cx| {
            closed.update(cx, |this, cx| {
                this.bot_editor_dialog_open = false;
                this.close_bot_editor(cx);
            })
        })
    });
}

/// The eight shapes, four to a row, each drawn in the colour chosen so far.
fn shape_picker(view: &Entity<ChatView>, rush: &RushTheme, cx: &App) -> gpui::Div {
    let Some(editor) = view.read(cx).bot_editor() else {
        return v_flex();
    };
    let current = editor
        .avatar
        .unwrap_or_else(|| super::avatar::resolve_bot_avatar("new-bot", None));
    let mut rows = v_flex().gap_1();
    for (row_index, row) in super::avatar::BotAvatarShape::ALL.chunks(4).enumerate() {
        let mut line = h_flex().gap_1();
        for (column, &shape) in row.iter().enumerate() {
            let mut preview = current;
            preview.shape = shape;
            let pick = view.clone();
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
                    .on_click(move |_, _, cx| {
                        pick.update(cx, |this, cx| this.choose_bot_avatar_shape(shape, cx))
                    })
                    .child(super::avatar::render_avatar_preview(preview, 46.0, cx)),
            );
        }
        rows = rows.child(line);
    }
    rows
}

/// The skin colours, eight to a row, each on the shape chosen so far.
fn color_picker(view: &Entity<ChatView>, rush: &RushTheme, cx: &App) -> gpui::Div {
    let Some(editor) = view.read(cx).bot_editor() else {
        return v_flex();
    };
    let current = editor
        .avatar
        .unwrap_or_else(|| super::avatar::resolve_bot_avatar("new-bot", None));
    let mut rows = v_flex().gap_1();
    for (row_index, row) in BOT_AVATAR_COLORS.chunks(8).enumerate() {
        let mut line = h_flex().gap_1();
        for (column, color) in row.iter().enumerate() {
            let mut preview = current;
            preview.color = color;
            let pick = view.clone();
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
                    .on_click(move |_, _, cx| {
                        pick.update(cx, |this, cx| this.choose_bot_avatar_color(color, cx))
                    })
                    .child(super::avatar::render_avatar_preview(preview, 30.0, cx)),
            );
        }
        rows = rows.child(line);
    }
    rows
}
