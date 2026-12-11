//! The main bot's display name is editable from its name in the chat UI.
use gpui::{
    App, AppContext as _, Context, Div, Entity, InteractiveElement as _, ParentElement as _,
    Styled as _, Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, WindowExt as _, h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit_assets::IconName;

use crate::models::agent_display_name;
use crate::state::AppState;
use crate::theme::{
    ActiveRushTheme as _, TYPE_MICRO, dialog_entrance, dialog_surface, field_control, icon_button,
    primary_button, secondary_button, toolbar_title,
};

/// Leave the name centered at rest. Reveal a separate button so clicking the surrounding
/// tile or header still performs its usual navigation.
pub(super) fn editable_name(group: &'static str, label: Div, app: Entity<AppState>) -> Div {
    h_flex()
        .group(group)
        .items_center()
        .justify_center()
        .min_w_0()
        .max_w_full()
        .child(label)
        .child(
            icon_button(group)
                .icon(IconName::Pencil)
                .accessibility_label("Rename main bot")
                .tooltip("Rename main bot")
                .w_0()
                .h(px(20.))
                .min_w_0()
                .p_0()
                .overflow_hidden()
                .flex_shrink_0()
                .group_hover(group, |style| style.w(px(20.)).ml_1())
                .focus_visible(|style| style.w(px(20.)).ml_1())
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    open(app.clone(), window, cx);
                }),
        )
}

struct NameEditor {
    app: Entity<AppState>,
    server_generation: u64,
    input: Entity<InputState>,
    saving: bool,
    error: Option<String>,
    _input_events: Subscription,
}

fn open(app: Entity<AppState>, window: &mut Window, cx: &mut App) {
    let state = app.read(cx);
    let current = agent_display_name("main", &state.agents).to_owned();
    let server_generation = state.connection_generation;
    let input = cx.new(|cx| InputState::new(window, cx).default_value(current));
    let editor = cx.new(|cx| {
        let subscription = cx.subscribe_in(
            &input,
            window,
            |editor: &mut NameEditor, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => editor.save(window, cx),
                InputEvent::Change if editor.error.take().is_some() => cx.notify(),
                _ => {}
            },
        );
        NameEditor {
            app,
            server_generation,
            input: input.clone(),
            saving: false,
            error: None,
            _input_events: subscription,
        }
    });
    window.open_dialog(cx, move |dialog, _, cx| {
        let form = editor.read(cx);
        let saving = form.saving;
        let rush = *cx.rush_theme();
        let confirm = editor.clone();
        let enter = editor.clone();
        let cancel = editor.clone();
        dialog
            .title(toolbar_title(div()).child("Rename main bot"))
            .centered()
            .w(px(340.))
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        field_control(Input::new(&form.input))
                            .aria_label("Main bot name")
                            .disabled(saving),
                    )
                    .when_some(form.error.clone(), |el, err| {
                        el.child(
                            div()
                                .text_size(TYPE_MICRO)
                                .text_color(rush.danger)
                                .child(err),
                        )
                    }),
            )
            .footer(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .child(
                        secondary_button("cancel-rename")
                            .label("Cancel")
                            .disabled(saving)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        primary_button("save-name")
                            .label(if saving { "Saving…" } else { "Save name" })
                            .disabled(saving)
                            .on_click(move |_, window, cx| {
                                confirm.update(cx, |form, cx| form.save(window, cx))
                            }),
                    ),
            )
            .close_button(!saving)
            .on_cancel(move |_, _, cx| !cancel.read(cx).saving)
            .on_ok(move |_, window, cx| {
                enter.update(cx, |form, cx| form.save(window, cx));
                false
            })
            .entrance(dialog_entrance())
            .map(|dialog| dialog_surface(dialog, &rush))
    });
    input.update(cx, |input, cx| {
        input.focus(window, cx);
        input.select_all(window, cx);
    });
}

impl NameEditor {
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let name = self.input.read(cx).value().trim().to_owned();
        let state = self.app.read(cx);
        let changed_server = "The active server changed. Reopen the name editor.";
        if name.is_empty() {
            self.error = Some("Enter a name.".into());
        } else if state.connection_generation != self.server_generation {
            self.error = Some(changed_server.into());
        } else if let Some(api) = state.api.clone().filter(|_| state.server_status.is_ready()) {
            if name == agent_display_name("main", &state.agents) {
                window.close_dialog(cx);
                return;
            }
            self.error = None;
            self.saving = true;
            let generation = self.server_generation;
            let editor = cx.weak_entity();
            let window = window.window_handle();
            self.app.update(cx, |app, cx| {
                app.spawn_tokio(
                    cx,
                    async move { api.rename_main_bot(&name).await },
                    move |app, result, cx| {
                        let error = if app.connection_generation != generation {
                            Some(changed_server.to_owned())
                        } else {
                            match result {
                                Ok(bot) if bot.id == "main" => {
                                    app.apply_main_name(bot, cx);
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
            self.error = Some("Connect to the server to save the name.".into());
        }
        cx.notify();
    }
}
