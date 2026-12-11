//! Providers › CLI providers while connected to a server on another machine: install a coding
//! agent CLI on that server, or sign it in through a page opened on this computer (`POST
//! /api/providers/clis/:cli/install|sign-in`, then `GET /api/providers/clis/setup/:id` until it
//! ends).

use std::time::Duration;

use gpui::{
    AnyElement, AppContext as _, ClipboardItem, Context, Entity, IntoElement, ParentElement,
    Styled, Window, div,
};
use gpui_component::{
    Disableable as _, IconName, h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;
use reqwest::Method;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::fonts::MONO_FONT_FAMILY;
use crate::models::CliProviderStatus;
use crate::theme::{RushTheme, TYPE_SECONDARY, action_icon, field_control_sm};

use super::SettingsView;
use super::components::{
    DotTone, inline_feedback, settings_group, settings_row, soft_button, status_line,
};

pub const CLI_SETUP_POLL: Duration = Duration::from_millis(1500);

/// One install or sign-in running on the server.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliSetup {
    pub id: String,
    pub cli: String,
    /// `install` or `sign_in`.
    pub kind: String,
    /// `running`, `waiting`, `done`, `failed` or `cancelled`.
    pub state: String,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub asks_for_code: bool,
    #[serde(default)]
    pub message: Option<String>,
}

impl CliSetup {
    pub fn finished(&self) -> bool {
        matches!(self.state.as_str(), "done" | "failed" | "cancelled")
    }

    fn is_install(&self) -> bool {
        self.kind == "install"
    }
}

pub struct CliSetupState {
    pub setup: CliSetup,
    /// The CLI's name, such as "Claude Code".
    pub name: String,
    pub code_input: Entity<InputState>,
    pub busy: bool,
    pub feedback: Option<(String, bool)>,
    /// The code was just copied: its button shows a check for a moment.
    pub copied: bool,
    poll: Option<gpui::Task<()>>,
}

impl CliSetupState {
    pub fn new(setup: CliSetup, name: String, code_input: Entity<InputState>) -> Self {
        Self {
            setup,
            name,
            code_input,
            busy: false,
            feedback: None,
            copied: false,
            poll: None,
        }
    }
}

/// The field for the code Claude Code's sign-in page shows; Enter sends it.
pub fn new_code_input(window: &mut Window, cx: &mut Context<SettingsView>) -> Entity<InputState> {
    let input =
        cx.new(|cx| InputState::new(window, cx).placeholder("Paste the code from the page"));
    cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
        if matches!(event, InputEvent::PressEnter { .. }) {
            this.send_cli_setup_code(cx);
        }
    })
    .detach();
    input
}

/// CLIs whose sign-in the server can run and hand over as a page to open here.
pub fn relays_sign_in(cli_id: &str) -> bool {
    matches!(cli_id, "codex" | "claude")
}

/// The card's title, status and what to do now.
pub fn setup_copy(name: &str, setup: &CliSetup) -> (String, DotTone, &'static str, Option<String>) {
    let title = if setup.is_install() {
        format!("Install {name} on the server")
    } else {
        format!("Sign in to {name} on the server")
    };
    let (tone, label) = match (setup.state.as_str(), setup.is_install()) {
        ("waiting", _) => (DotTone::Live, "Waiting for you"),
        ("done", true) => (DotTone::Ok, "Installed"),
        ("done", false) => (DotTone::Ok, "Signed in"),
        ("failed", true) => (DotTone::Bad, "Install failed"),
        ("failed", false) => (DotTone::Bad, "Sign-in failed"),
        ("cancelled", _) => (DotTone::Idle, "Stopped"),
        (_, true) => (DotTone::Live, "Installing"),
        (_, false) => (DotTone::Live, "Starting sign-in"),
    };
    let detail = match setup.state.as_str() {
        "waiting" if setup.asks_for_code => {
            Some("Open the sign-in page, sign in, then paste the code it shows here.".to_owned())
        }
        "waiting" => Some("Open the sign-in page and enter this code there.".to_owned()),
        _ => setup.message.clone(),
    };
    (title, tone, label, detail)
}

impl SettingsView {
    /// Starts installing `cli` on the server, or signing it in there.
    pub(crate) fn start_cli_setup(
        &mut self,
        cli: &CliProviderStatus,
        install: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        if self.cli_setup.as_ref().is_some_and(|s| !s.setup.finished()) {
            return;
        }
        let code_input = new_code_input(window, cx);
        let name = cli.name.clone();
        let path = format!(
            "/api/providers/clis/{}/{}",
            cli.id,
            if install { "install" } else { "sign-in" }
        );
        self.cli_providers_feedback = None;
        self.spawn_api(
            cx,
            async move { api.post_json::<CliSetup>(&path, Some(&json!({}))).await },
            move |view, res, cx| match res {
                Ok(setup) => {
                    view.cli_setup = Some(CliSetupState::new(setup, name, code_input));
                    view.poll_cli_setup(cx);
                }
                Err(err) => view.cli_providers_feedback = Some((err.message, true)),
            },
        );
    }

    /// Re-reads the running setup every [`CLI_SETUP_POLL`] until it ends.
    fn poll_cli_setup(&mut self, cx: &mut Context<Self>) {
        let task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(CLI_SETUP_POLL).await;
                let next = this.update(cx, |view, cx| {
                    let running = view
                        .cli_setup
                        .as_ref()
                        .filter(|s| !s.setup.finished())
                        .map(|s| s.setup.id.clone());
                    if let Some(id) = running.as_ref() {
                        view.read_cli_setup(id.clone(), cx);
                    }
                    running.is_some()
                });
                if !matches!(next, Ok(true)) {
                    break;
                }
            }
        });
        if let Some(state) = self.cli_setup.as_mut() {
            state.poll = Some(task);
        }
    }

    fn read_cli_setup(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        let path = format!("/api/providers/clis/setup/{id}");
        self.spawn_api(
            cx,
            async move { api.get::<CliSetup>(&path).await },
            move |view, res, cx| match res {
                Ok(setup) => view.apply_cli_setup(setup, cx),
                Err(err) => {
                    if let Some(state) = view.cli_setup.as_mut().filter(|s| s.setup.id == id) {
                        state.setup.state = "failed".to_owned();
                        state.setup.message = Some(err.message);
                    }
                }
            },
        );
    }

    fn apply_cli_setup(&mut self, setup: CliSetup, cx: &mut Context<Self>) {
        let Some(state) = self.cli_setup.as_mut().filter(|s| s.setup.id == setup.id) else {
            return;
        };
        let newly_done = setup.state == "done" && state.setup.state != "done";
        let id = setup.id.clone();
        state.setup = setup;
        if newly_done {
            self.refresh_cli_providers_and_usage(cx);
            self.app_state
                .update(cx, |s, cx| s.refresh_capabilities(cx));
            // The list below already shows the result, so the finished card steps aside.
            self.after_note_time(cx, move |view| {
                if view
                    .cli_setup
                    .as_ref()
                    .is_some_and(|s| s.setup.id == id && s.setup.state == "done")
                {
                    view.cli_setup = None;
                }
            });
        }
    }

    /// Hands the code the sign-in page showed to the CLI waiting on the server.
    pub(crate) fn send_cli_setup_code(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        let Some(state) = self.cli_setup.as_mut() else {
            return;
        };
        let code = state.code_input.read(cx).value().trim().to_owned();
        if code.is_empty() || state.busy || state.setup.state != "waiting" {
            return;
        }
        state.busy = true;
        state.feedback = None;
        let path = format!("/api/providers/clis/setup/{}/code", state.setup.id);
        self.spawn_api(
            cx,
            async move {
                api.post_json::<CliSetup>(&path, Some(&json!({ "code": code })))
                    .await
            },
            |view, res, cx| {
                if let Some(state) = view.cli_setup.as_mut() {
                    state.busy = false;
                    if let Err(err) = &res {
                        state.feedback = Some((err.message.clone(), true));
                    }
                }
                if let Ok(setup) = res {
                    view.apply_cli_setup(setup, cx);
                }
            },
        );
    }

    /// Stops a running setup, or hides a finished one.
    pub(crate) fn close_cli_setup(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.cli_setup.take() else {
            return;
        };
        if state.setup.finished() {
            cx.notify();
            return;
        }
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        let path = format!("/api/providers/clis/setup/{}", state.setup.id);
        self.spawn_api(
            cx,
            async move { api.send_json::<Value>(Method::DELETE, &path, None).await },
            |_, _, _| {},
        );
    }
}

pub fn render_cli_setup_card(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> Option<gpui::Div> {
    let state = view.cli_setup.as_ref()?;
    let setup = &state.setup;
    let (title, tone, label, detail) = setup_copy(&state.name, setup);
    let waiting = setup.state == "waiting";

    let mut actions: Vec<AnyElement> = Vec::new();
    if let Some(url) = setup.url.clone().filter(|_| waiting) {
        actions.push(
            soft_button("cli-setup-open-page", cx, rush)
                .icon(IconName::ExternalLink)
                .label("Open sign-in page")
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.app_state.update(cx, |s, _| s.open_external_url(&url));
                }))
                .into_any_element(),
        );
    }
    actions.push(
        action_icon(
            "cli-setup-close",
            KitIcon::X,
            if setup.finished() {
                "Dismiss"
            } else if setup.is_install() {
                "Cancel install"
            } else {
                "Cancel sign-in"
            },
        )
        .on_click(cx.listener(|this, _, _, cx| this.close_cli_setup(cx)))
        .into_any_element(),
    );

    let mut rows = vec![
        settings_row(
            title,
            Some(status_line(tone, label, None, false, rush)),
            detail,
            actions,
            rush,
        )
        .into_any_element(),
    ];

    if waiting
        && !setup.asks_for_code
        && let Some(code) = setup.code.clone()
    {
        let copied = code.clone();
        rows.push(
            h_flex()
                .w_full()
                .py_2p5()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(TYPE_SECONDARY)
                        .text_color(rush.text)
                        .child(code),
                )
                .child(
                    action_icon(
                        "cli-setup-copy-code",
                        if state.copied {
                            KitIcon::Check
                        } else {
                            KitIcon::Copy
                        },
                        if state.copied {
                            "Code copied"
                        } else {
                            "Copy code"
                        },
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
                        let Some(state) = this.cli_setup.as_mut() else {
                            return;
                        };
                        state.copied = true;
                        let id = state.setup.id.clone();
                        this.after_note_time(cx, move |view| {
                            if let Some(state) =
                                view.cli_setup.as_mut().filter(|s| s.setup.id == id)
                            {
                                state.copied = false;
                            }
                        });
                        cx.notify();
                    })),
                )
                .into_any_element(),
        );
    }

    if waiting && setup.asks_for_code {
        rows.push(
            h_flex()
                .w_full()
                .py_2p5()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .child(field_control_sm(Input::new(&state.code_input))),
                )
                .child(
                    soft_button("cli-setup-send-code", cx, rush)
                        .label("Send code")
                        .loading(state.busy)
                        .disabled(state.busy)
                        .on_click(cx.listener(|this, _, _, cx| this.send_cli_setup_code(cx))),
                )
                .into_any_element(),
        );
    }

    if let Some((message, is_err)) = state.feedback.as_ref() {
        rows.push(
            v_flex()
                .py_3()
                .child(inline_feedback(message, *is_err, rush))
                .into_any_element(),
        );
    }

    Some(settings_group(
        Some("On the server"),
        None,
        None,
        rows,
        rush,
    ))
}

#[cfg(test)]
#[path = "cli_setup_tests.rs"]
mod tests;
