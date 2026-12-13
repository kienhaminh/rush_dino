//! The main bot's display name is editable from its name in the chat UI.
use gpui::{
    App, AppContext as _, Context, Div, Entity, InteractiveElement as _, ParentElement as _,
    Styled as _, Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, Icon, WindowExt as _, h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit_assets::IconName;

use crate::models::agent_display_name;
use crate::state::AppState;
use crate::theme::{
    ActiveRushTheme as _, TYPE_MICRO, dialog_entrance, dialog_surface, field_control, ghost_button,
    icon_button, primary_button, toolbar_title,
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
                        ghost_button("cancel-rename")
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
                                Ok(bot) if bot.is_main() => {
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

/// The Bot Info identity fields edit in place and remain attached to their original bot.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum IdentityKind {
    Name,
    Label,
}

pub(crate) struct IdentityEdit {
    bot_id: String,
    kind: IdentityKind,
    input: Entity<InputState>,
    generation: u64,
    identity: std::rc::Rc<()>,
    saving: bool,
    error: Option<String>,
    _events: Subscription,
}

fn validate_identity(kind: IdentityKind, value: &str) -> Result<String, &'static str> {
    let value = value.trim();
    if kind == IdentityKind::Name && value.is_empty() {
        return Err("Enter a name.");
    }
    if kind == IdentityKind::Label && value.chars().count() > 120 {
        return Err("Use 120 characters or fewer.");
    }
    Ok(value.to_owned())
}

impl super::ChatView {
    fn edit_identity(
        &mut self,
        bot: crate::models::AgentSummary,
        kind: IdentityKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let value = match kind {
            IdentityKind::Name => bot.name,
            IdentityKind::Label => bot.description,
        };
        let input = cx.new(|cx| InputState::new(window, cx).default_value(value));
        let events = cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.save_identity(cx);
            }
        });
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        self.identity_edit = Some(IdentityEdit {
            bot_id: bot.id,
            kind,
            input,
            generation: self.app_state().read(cx).connection_generation,
            identity: std::rc::Rc::new(()),
            saving: false,
            error: None,
            _events: events,
        });
        cx.notify();
    }

    fn save_identity(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = &self.identity_edit else {
            return;
        };
        if edit.saving {
            return;
        }
        let value = match validate_identity(edit.kind, &edit.input.read(cx).value()) {
            Ok(value) => value,
            Err(message) => {
                if let Some(edit) = &mut self.identity_edit {
                    edit.error = Some(message.into());
                }
                cx.notify();
                return;
            }
        };
        let state = self.app_state().read(cx);
        let Some(api) = state.api.clone().filter(|_| {
            state.server_status.is_ready() && state.connection_generation == edit.generation
        }) else {
            if let Some(edit) = &mut self.identity_edit {
                edit.error = Some("Connect to the server to save.".into());
            }
            cx.notify();
            return;
        };
        let bot_id = edit.bot_id.clone();
        let expected = bot_id.clone();
        let kind = edit.kind;
        let generation = edit.generation;
        let identity = std::rc::Rc::clone(&edit.identity);
        if let Some(edit) = &mut self.identity_edit {
            edit.saving = true;
            edit.error = None;
        }
        let view = cx.weak_entity();
        self.app_state().update(cx, |app, cx| {
            app.spawn_tokio(
                cx,
                async move {
                    match kind {
                        IdentityKind::Name => {
                            api.update_agent_identity(&bot_id, Some(&value), None).await
                        }
                        IdentityKind::Label => {
                            api.update_agent_identity(&bot_id, None, Some(&value)).await
                        }
                    }
                },
                move |app, result, cx| {
                    if app.connection_generation != generation {
                        let _ = view.update(cx, |view, cx| {
                            if let Some(edit) = &mut view.identity_edit
                                && std::rc::Rc::ptr_eq(&edit.identity, &identity)
                            {
                                edit.saving = false;
                                edit.error =
                                    Some("The active server changed. Reopen this field.".into());
                                cx.notify();
                            }
                        });
                        return;
                    }
                    let mut saved = None;
                    let _ = view.update(cx, |view, cx| {
                        let same = view
                            .identity_edit
                            .as_ref()
                            .is_some_and(|edit| std::rc::Rc::ptr_eq(&edit.identity, &identity));
                        match result {
                            Ok(bot) if bot.id == expected => {
                                saved = Some(bot);
                                if same {
                                    view.identity_edit = None;
                                }
                            }
                            Ok(_) if same => {
                                if let Some(edit) = &mut view.identity_edit {
                                    edit.saving = false;
                                    edit.error =
                                        Some("The server returned a different bot.".into());
                                }
                            }
                            Err(error) if same => {
                                if let Some(edit) = &mut view.identity_edit {
                                    edit.saving = false;
                                    edit.error = Some(error.message);
                                }
                            }
                            _ => {}
                        }
                        cx.notify();
                    });
                    if let Some(bot) = saved {
                        app.apply_bot_identity(bot, kind == IdentityKind::Name, cx);
                    }
                },
            );
        });
        cx.notify();
    }
}

pub(super) fn identity_field(
    view: &super::ChatView,
    bot: &crate::models::AgentSummary,
    kind: IdentityKind,
    rush: crate::theme::RushTheme,
    cx: &mut Context<super::ChatView>,
) -> gpui::AnyElement {
    use gpui::IntoElement as _;
    let editing = view
        .identity_edit
        .as_ref()
        .filter(|edit| edit.bot_id == bot.id && edit.kind == kind);
    if let Some(edit) = editing {
        return v_flex()
            .w_full()
            .max_w(px(280.))
            .gap_1()
            .on_key_down(cx.listener(|view, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape"
                    && view.identity_edit.as_ref().is_some_and(|edit| !edit.saving)
                {
                    view.identity_edit = None;
                    cx.notify();
                }
            }))
            .child(
                h_flex()
                    .w_full()
                    .gap_1()
                    .items_center()
                    .child(
                        div().flex_1().min_w_0().child(
                            field_control(Input::new(&edit.input))
                                .aria_label(match kind {
                                    IdentityKind::Name => "Bot name",
                                    IdentityKind::Label => "Bot label",
                                })
                                .disabled(edit.saving),
                        ),
                    )
                    .child(
                        icon_button("identity-save")
                            .icon(IconName::Check)
                            .tooltip("Save")
                            .disabled(edit.saving)
                            .on_click(cx.listener(|view, _, _, cx| view.save_identity(cx))),
                    )
                    .child(
                        icon_button("identity-cancel")
                            .icon(IconName::Close)
                            .tooltip("Cancel")
                            .disabled(edit.saving)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.identity_edit = None;
                                cx.notify();
                            })),
                    ),
            )
            .when_some(edit.error.clone(), |el, err| {
                el.child(
                    div()
                        .text_size(TYPE_MICRO)
                        .text_color(rush.danger)
                        .child(err),
                )
            })
            .into_any_element();
    }
    let text = match kind {
        IdentityKind::Name => bot.name.clone(),
        IdentityKind::Label if bot.description.trim().is_empty() => "Add a label".into(),
        IdentityKind::Label => bot.description.clone(),
    };
    let id = match kind {
        IdentityKind::Name => "identity-edit-name",
        IdentityKind::Label => "identity-edit-label",
    };
    let bot = bot.clone();
    ghost_button(id)
        .max_w(px(290.))
        .min_w_0()
        .gap_1()
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(match kind {
                    IdentityKind::Name => crate::theme::TYPE_HEADLINE,
                    IdentityKind::Label => crate::theme::TYPE_SECONDARY,
                })
                .text_color(match kind {
                    IdentityKind::Name => rush.text,
                    IdentityKind::Label => rush.text_muted,
                })
                .child(text),
        )
        .child(
            Icon::new(IconName::Pencil)
                .size(px(12.))
                .flex_shrink_0()
                .text_color(rush.icon),
        )
        .tooltip(match kind {
            IdentityKind::Name => "Edit name",
            IdentityKind::Label => "Edit label",
        })
        .on_click(
            cx.listener(move |view, _, window, cx| {
                view.edit_identity(bot.clone(), kind, window, cx)
            }),
        )
        .into_any_element()
}

#[cfg(test)]
mod identity_tests {
    use super::*;
    #[test]
    fn name_is_required_and_label_can_be_cleared() {
        assert!(validate_identity(IdentityKind::Name, "  ").is_err());
        assert_eq!(
            validate_identity(IdentityKind::Name, "  Builder ").unwrap(),
            "Builder"
        );
        assert_eq!(validate_identity(IdentityKind::Label, " ").unwrap(), "");
        assert!(validate_identity(IdentityKind::Label, &"a".repeat(121)).is_err());
    }
}
