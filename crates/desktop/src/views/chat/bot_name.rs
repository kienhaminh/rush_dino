//! A bot's display name is editable from the Bot Info sidebar.
use gpui::{
    AppContext as _, Context, Div, Entity, InteractiveElement as _, ParentElement as _,
    Styled as _, Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, Icon, h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit_assets::IconName;

use super::bot_form::validate_bot_name;
use crate::theme::{
    error_line, field_control, field_invalid, ghost_button, hover_scope, icon_button,
};

/// The Bot Info identity fields edit in place and remain attached to their original bot.
pub(crate) struct IdentityEdit {
    bot_id: String,
    input: Entity<InputState>,
    generation: u64,
    identity: std::rc::Rc<()>,
    saving: bool,
    error: Option<String>,
    _events: Subscription,
}

impl super::ChatView {
    fn edit_identity(
        &mut self,
        bot: crate::models::AgentSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(bot.name));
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
        let value = match validate_bot_name(&edit.input.read(cx).value()) {
            Ok(value) => value.to_owned(),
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
                async move { api.update_agent_name(&bot_id, &value).await },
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
                        app.apply_bot_name(bot, cx);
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
    rush: crate::theme::RushTheme,
    cx: &mut Context<super::ChatView>,
) -> gpui::AnyElement {
    use gpui::IntoElement as _;
    let editing = view
        .identity_edit
        .as_ref()
        .filter(|edit| edit.bot_id == bot.id);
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
                        div().flex_1().min_w_0().child(field_invalid(
                            field_control(Input::new(&edit.input), &rush)
                                .aria_label("Bot name")
                                .disabled(edit.saving),
                            edit.error.is_some()
                                && validate_bot_name(&edit.input.read(cx).value()).is_err(),
                            &rush,
                        )),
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
                el.child(error_line(&err, &rush))
            })
            .into_any_element();
    }
    let id = "identity-edit-name";
    let text = bot.name.clone();
    let bot = bot.clone();
    let on_click = cx.listener(move |view, _, window, cx| {
        view.edit_identity(bot.clone(), window, cx);
    });
    hover_scope("identity-edit-name-scope", move |progress, _, _| {
        div().id("identity-edit-name-scope").child(
            ghost_button(id)
                .h(crate::theme::CONTROL_HEIGHT)
                .max_w(px(290.))
                .min_w_0()
                .child(
                    crate::theme::page_title(div())
                        .min_w_0()
                        .truncate()
                        .text_color(rush.text)
                        .child(text),
                )
                .child(hover_pencil(progress, crate::theme::ICON_MD, rush))
                .tooltip("Edit name")
                .on_click(on_click),
        )
    })
    .into_any_element()
}

pub(super) fn hover_pencil(
    progress: f32,
    size: gpui::Pixels,
    rush: crate::theme::RushTheme,
) -> Div {
    let size_px = f32::from(size);
    div()
        .w(px(size_px * progress))
        .h(size)
        .ml(px(4.0 * progress))
        .overflow_hidden()
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .opacity(progress)
        .when(progress <= 0.01, |s| s.invisible())
        .child(Icon::new(IconName::Pencil).size(size).text_color(rush.icon))
}

#[cfg(test)]
mod identity_tests {
    use super::*;
    #[test]
    fn name_is_required() {
        assert!(validate_bot_name("  ").is_err());
        assert_eq!(validate_bot_name("  Builder ").unwrap(), "Builder");
    }
}
