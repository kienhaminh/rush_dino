use gpui::{
    App, Context, Entity, ParentElement as _, Styled as _, Window, prelude::FluentBuilder as _,
};
use gpui_component::{Disableable as _, WindowExt as _, input::Input, v_flex};

use crate::theme::{
    ActiveRushTheme as _, DialogWidth, dialog_footer, dialog_frame, dialog_title, error_line,
    field_area, field_control, field_invalid, form_field, ghost_button, primary_button,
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
            .child(form_field(
                "Name",
                field_invalid(
                    field_control(Input::new(&editor.name_input)),
                    editor.name_invalid,
                    &rush,
                ),
                &rush,
            ))
            .child(form_field(
                "What it does",
                field_control(Input::new(&editor.description_input)),
                &rush,
            ))
            .child(form_field(
                "Personality",
                field_area(&editor.system_prompt_input),
                &rush,
            ))
            .when_some(editor.error.clone(), |form, err| {
                form.child(error_line(&err, &rush))
            });
        let (cancel, save, guard, closed) =
            (view.clone(), view.clone(), view.clone(), view.clone());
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
