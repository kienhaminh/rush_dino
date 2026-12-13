//! Edit the user-authored personality of the selected bot.
use crate::models::AgentSummary;
use crate::state::AppState;
use crate::theme::{
    ActiveRushTheme as _, TYPE_MICRO, dialog_entrance, dialog_surface, field_area, primary_button,
    secondary_button, toolbar_title,
};
use gpui::{
    App, AppContext as _, Context, Entity, ParentElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{Disableable as _, WindowExt as _, h_flex, input::TextareaState, v_flex};

struct PersonalityEditor {
    app: Entity<AppState>,
    bot_id: String,
    server_generation: u64,
    input: Entity<TextareaState>,
    saving: bool,
    error: Option<String>,
}

pub(super) fn open(app: Entity<AppState>, bot: AgentSummary, window: &mut Window, cx: &mut App) {
    let server_generation = app.read(cx).connection_generation;
    let input = cx.new(|cx| {
        TextareaState::new(window, cx)
            .default_value(bot.system_prompt)
            .placeholder("e.g. Curious, direct and friendly")
            .auto_grow(4, 12)
    });
    let editor = cx.new(|_| PersonalityEditor {
        app,
        bot_id: bot.id,
        server_generation,
        input: input.clone(),
        saving: false,
        error: None,
    });
    window.open_dialog(cx, move |dialog, _, cx| {
        let form = editor.read(cx);
        let saving = form.saving;
        let rush = *cx.rush_theme();
        let confirm = editor.clone();
        let cancel = editor.clone();
        dialog
            .title(toolbar_title(div()).child("Edit personality"))
            .centered()
            .w(px(480.))
            .child(v_flex().gap_2().child(field_area(&form.input)).when_some(
                form.error.clone(),
                |el, err| {
                    el.child(
                        div()
                            .text_size(TYPE_MICRO)
                            .text_color(rush.danger)
                            .child(err),
                    )
                },
            ))
            .footer(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .child(
                        secondary_button("cancel-personality")
                            .label("Cancel")
                            .disabled(saving)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        primary_button("save-personality")
                            .label(if saving { "Saving…" } else { "Save" })
                            .disabled(saving)
                            .on_click(move |_, window, cx| {
                                confirm.update(cx, |form, cx| form.save(window, cx))
                            }),
                    ),
            )
            .close_button(!saving)
            .on_cancel(move |_, _, cx| !cancel.read(cx).saving)
            .entrance(dialog_entrance())
            .map(|dialog| dialog_surface(dialog, &rush))
    });
    input.update(cx, |input, cx| input.focus(window, cx));
}
impl PersonalityEditor {
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let body = self.input.read(cx).value().to_string();
        let state = self.app.read(cx);
        let changed_server = "The active server changed. Reopen the personality editor.";
        if state.connection_generation != self.server_generation {
            self.error = Some(changed_server.into());
        } else if let Some(api) = state.api.clone().filter(|_| state.server_status.is_ready()) {
            self.error = None;
            self.saving = true;
            let generation = self.server_generation;
            let bot_id = self.bot_id.clone();
            let expected_id = bot_id.clone();
            let editor = cx.weak_entity();
            let window = window.window_handle();
            self.app.update(cx, |app, cx| {
                app.spawn_tokio(
                    cx,
                    async move { api.update_agent_personality(&bot_id, &body).await },
                    move |app, result, cx| {
                        let error = if app.connection_generation != generation {
                            Some(changed_server.to_owned())
                        } else {
                            match result {
                                Ok(bot) if bot.id == expected_id => {
                                    app.apply_bot_personality(bot, cx);
                                    None
                                }
                                Ok(_) => Some("The server returned a different bot.".into()),
                                Err(err) => Some(err.message),
                            }
                        };
                        if let Some(message) = error {
                            let _ = editor.update(cx, |form, cx| {
                                form.saving = false;
                                form.error = Some(message);
                                cx.notify();
                            });
                        } else if editor.upgrade().is_some() {
                            let _ = window.update(cx, |_, window, cx| window.close_dialog(cx));
                        }
                    },
                );
            });
        } else {
            self.error = Some("Connect to the server to save the personality.".into());
        }
        cx.notify();
    }
}
