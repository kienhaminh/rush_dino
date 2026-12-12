//! The per-bot Telegram dialog: connect a BotFather token, pair one private chat,
//! disconnect (web `BotTelegramDialog`, routes `/api/agents/:id/telegram`).

pub mod model;

#[cfg(test)]
mod telegram_tests;

/// Fixture seam for `capture_ui`: the dialog normally loads from the server.
#[cfg(feature = "visual-snapshot")]
pub mod snapshot {
    use std::cell::RefCell;

    use serde_json::Value;

    thread_local! {
        static FIXTURE: RefCell<Option<Value>> = const { RefCell::new(None) };
    }

    /// Seeds every dialog opened on this thread from now on; `None` clears it.
    pub fn set(fixture: Option<Value>) {
        FIXTURE.with(|f| *f.borrow_mut() = fixture);
    }

    pub(super) fn current() -> Option<Value> {
        FIXTURE.with(|f| f.borrow().clone())
    }
}

use std::time::Duration;

use crate::client::{ApiClient, ApiError};
use crate::fonts::MONO_FONT_FAMILY;
use crate::state::AppState;
use crate::theme::{
    ActiveRushTheme, NOTE_HIDE_AFTER, RADIUS_MD, RushTheme, TYPE_MICRO, TYPE_SECONDARY,
    action_icon, destructive_button, dialog_entrance, dialog_surface, field_control, ghost_button,
    primary_button, secondary_button, section_heading, toolbar_title,
};
use gpui::{
    App, AppContext as _, ClipboardItem, Context, Div, Entity, InteractiveElement as _,
    IntoElement, ParentElement, Render, SharedString, StatefulInteractiveElement as _, Styled,
    Subscription, Task, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable, Icon, IconName, WindowExt as _,
    button::Button,
    h_flex,
    input::{Input, InputEvent, InputState},
    tooltip::Tooltip,
    v_flex,
};

use gpui_kit_assets::IconName as KitIcon;

use self::model::{
    TelegramConnection, bot_link, pair_command, pair_label, paired_chat, submit_label,
    validate_token,
};

/// How often the dialog re-reads the status while it waits for the pairing message.
const PAIRING_POLL: Duration = Duration::from_millis(2500);
const DIALOG_WIDTH: f32 = 420.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Connect,
    Enable,
    Pair,
    Disconnect,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel {
    Overview,
    Token,
    Disconnect,
}

pub struct TelegramDialog {
    /// The token field takes focus the first frame it is shown (after the status loads),
    /// not at creation, when the dialog itself takes focus and the field is not drawn yet.
    focus_pending: bool,
    app_state: Entity<AppState>,
    agent_id: String,
    name: String,
    token_input: Entity<InputState>,
    panel: Panel,
    /// Set when the token must be wiped from the field on the next render (needs a window).
    clear_token: bool,
    status: Option<TelegramConnection>,
    load_error: Option<String>,
    action_error: Option<String>,
    validation_error: Option<&'static str>,
    busy: Option<Action>,
    /// Bumped by every action, so a status read sent before it cannot overwrite its result.
    generation: u64,
    copied: bool,
    _poll: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

/// Opens the Telegram dialog for one bot. The dialog owns its state; closing it drops the
/// typed token with it.
pub fn open_telegram_dialog(
    app_state: Entity<AppState>,
    agent_id: String,
    name: String,
    window: &mut Window,
    cx: &mut App,
) {
    let dialog = cx.new(|cx| TelegramDialog::new(app_state, agent_id, name, window, cx));
    window.open_dialog(cx, move |d, _, cx| {
        // Rebuilt every frame: while a request runs, Escape, the backdrop and × cannot close
        // the dialog, so its result (or error) is never lost.
        let busy = dialog.read(cx).busy.is_some();
        let on_close = dialog.clone();
        let guard_cancel = dialog.clone();
        let guard_ok = dialog.clone();
        let title = dialog.read(cx).title();
        let footer = dialog.update(cx, |view, cx| view.footer(cx));
        d.title(
            h_flex()
                .mr_6()
                .min_w_0()
                .items_center()
                .gap_2()
                .when_some(
                    crate::brand_logos::render_provider_logo("telegram", 20.0, cx),
                    |row, logo| row.child(logo),
                )
                .child(toolbar_title(div()).min_w_0().truncate().child(title)),
        )
        .w(px(DIALOG_WIDTH))
        .centered()
        .px_5()
        .py_4()
        .child(dialog.clone())
        .when_some(footer, |d, footer| d.footer(footer))
        .close_button(!busy)
        .on_cancel(move |_, _, cx| model::may_close(guard_cancel.read(cx).busy.is_some()))
        // Enter never closes the dialog: it connects with the typed token (or says why it
        // cannot) when the form is shown and nothing is running.
        .on_ok(move |_, _, cx| {
            guard_ok.update(cx, |d, cx| d.press_enter(cx));
            false
        })
        // Runs on every close (×, Escape, backdrop): the typed token is wiped.
        .on_close(move |_, window, cx| {
            on_close.update(cx, |d, cx| d.wipe_token(window, cx));
        })
        .entrance(dialog_entrance())
        .map(|d| dialog_surface(d, cx.rush_theme()))
    });
}

impl TelegramDialog {
    fn new(
        app_state: Entity<AppState>,
        agent_id: String,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let token_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Paste your token")
        });
        let submit_on_enter =
            cx.subscribe(
                &token_input,
                |this, _, event: &InputEvent, cx| match event {
                    InputEvent::PressEnter { .. } => this.press_enter(cx),
                    InputEvent::Change if this.validation_error.is_some() => {
                        this.validation_error = None;
                        cx.notify();
                    }
                    _ => {}
                },
            );
        let mut dialog = Self {
            app_state,
            agent_id,
            name,
            token_input,
            panel: Panel::Overview,
            clear_token: false,
            status: None,
            load_error: None,
            action_error: None,
            validation_error: None,
            busy: None,
            generation: 0,
            copied: false,
            focus_pending: true,
            _poll: None,
            _subscriptions: vec![submit_on_enter],
        };
        #[cfg(feature = "visual-snapshot")]
        if let Some(fixture) = snapshot::current() {
            // A status object, plus optional `loadError` (no status) and `busy: true`.
            dialog.load_error = fixture
                .get("loadError")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned);
            if dialog.load_error.is_none() {
                dialog.status = serde_json::from_value(fixture.clone()).ok();
            }
            if fixture.get("busy").and_then(serde_json::Value::as_bool) == Some(true) {
                dialog.busy = Some(Action::Connect);
            }
            return dialog;
        }
        dialog.load(cx);
        dialog._poll = Some(dialog.start_pairing_poll(cx));
        dialog
    }

    fn run<F>(
        &self,
        cx: &mut Context<Self>,
        fut: F,
        on_done: impl FnOnce(&mut Self, Result<TelegramConnection, ApiError>, &mut Context<Self>)
        + 'static,
    ) where
        F: std::future::Future<Output = Result<TelegramConnection, ApiError>> + Send + 'static,
    {
        let rt = self.app_state.read(cx).runtime().clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        rt.spawn(async move {
            let _ = tx.send(fut.await);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(result) = rx.await {
                let _ = this.update(cx, |view, cx| {
                    on_done(view, result, cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            self.load_error = Some("The server is not connected.".to_owned());
            return;
        };
        let agent_id = self.agent_id.clone();
        let generation = self.generation;
        self.run(
            cx,
            async move { api.get(&ApiClient::telegram_path(&agent_id, "")).await },
            move |view, result, _| {
                if !model::read_is_current(generation, view.generation) {
                    return;
                }
                match result {
                    Ok(status) => {
                        view.status = Some(status);
                        view.load_error = None;
                    }
                    // A failed poll keeps the status already shown.
                    Err(err) if view.status.is_none() => view.load_error = Some(err.message),
                    Err(_) => {}
                }
            },
        );
    }

    fn start_pairing_poll(&self, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(PAIRING_POLL).await;
                let alive = this.update(cx, |view, cx| {
                    let pairing = view.status.as_ref().is_some_and(|s| s.state == "pairing");
                    if pairing && view.busy.is_none() {
                        view.load(cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
    }

    fn press_enter(&mut self, cx: &mut Context<Self>) {
        if model::enter_submits(
            self.active_panel() == Some(Panel::Token),
            self.busy.is_some(),
        ) {
            self.act(Action::Connect, cx);
        }
    }

    fn act(&mut self, action: Action, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        // A bad or empty token is named first, whatever the server's state.
        let token = match action {
            Action::Connect => {
                let raw = self.token_input.read(cx).value().to_string();
                match validate_token(&raw) {
                    Ok(token) => Some(token),
                    Err(message) => {
                        self.validation_error = Some(message);
                        cx.notify();
                        return;
                    }
                }
            }
            Action::Enable | Action::Pair | Action::Disconnect => None,
        };
        let state = self.app_state.read(cx);
        let api = state.api.clone().filter(|_| state.server_status.is_ready());
        let Some(api) = api else {
            self.action_error = Some(model::SERVER_NOT_READY.to_owned());
            cx.notify();
            return;
        };
        self.validation_error = None;
        self.action_error = None;
        self.busy = Some(action);
        self.generation += 1;
        cx.notify();
        let agent_id = self.agent_id.clone();
        self.run(
            cx,
            async move {
                match action {
                    Action::Connect | Action::Enable => {
                        api.connect_agent_telegram(&agent_id, token.as_deref())
                            .await
                    }
                    Action::Pair => api.pair_agent_telegram(&agent_id).await,
                    Action::Disconnect => api.disconnect_agent_telegram(&agent_id).await,
                }
            },
            move |view, result, cx| {
                view.busy = None;
                match result {
                    Ok(status) => {
                        view.status = Some(status);
                        view.panel = Panel::Overview;
                        view.copied = false;
                        if matches!(action, Action::Connect | Action::Disconnect) {
                            view.clear_token = true;
                            view.focus_pending = true;
                        }
                        view.app_state.update(cx, |s, cx| s.refresh_telegram(cx));
                    }
                    Err(err) => view.action_error = Some(err.message),
                }
            },
        );
    }

    fn wipe_token(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.token_input.update(cx, |input, cx| {
            input.set_masked(true, window, cx);
            input.set_value("", window, cx);
        });
        self.clear_token = false;
    }

    fn copy_command(&mut self, cx: &mut Context<Self>) {
        let Some(command) = self.status.as_ref().and_then(pair_command) else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(command));
        self.copied = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(NOTE_HIDE_AFTER).await;
            let _ = this.update(cx, |view, cx| {
                view.copied = false;
                cx.notify();
            });
        })
        .detach();
    }
}

fn note(text: impl Into<SharedString>, rush: &RushTheme) -> gpui::Div {
    div()
        .text_size(TYPE_MICRO)
        .line_height(px(16.0))
        .text_color(rush.text_muted)
        .child(text.into())
}

fn error_line(text: &str, rush: &RushTheme) -> gpui::Div {
    h_flex()
        .gap_1p5()
        .items_start()
        .child(
            Icon::new(IconName::CircleX)
                .size(px(14.0))
                .text_color(rush.danger),
        )
        .child(
            div()
                .text_size(TYPE_MICRO)
                .line_height(px(16.0))
                .text_color(rush.danger)
                .child(text.to_owned()),
        )
}

impl TelegramDialog {
    fn active_panel(&self) -> Option<Panel> {
        self.status.as_ref().map(|s| {
            if s.token_configured {
                self.panel
            } else {
                Panel::Token
            }
        })
    }

    fn title(&self) -> String {
        match (self.active_panel(), self.status.as_ref()) {
            (Some(Panel::Token), Some(s)) if !s.token_configured => {
                format!("Connect {} to Telegram", self.name)
            }
            (Some(Panel::Token), _) => "Replace bot token".to_owned(),
            (Some(Panel::Disconnect), _) => "Disconnect Telegram?".to_owned(),
            (Some(Panel::Overview), Some(s)) if s.can_enable() => "Telegram is off".to_owned(),
            (Some(Panel::Overview), Some(s)) if s.state == "pairing" => {
                "Pair your private chat".to_owned()
            }
            (Some(Panel::Overview), Some(s)) if s.state == "connected" => "Connected".to_owned(),
            _ => format!("Telegram for {}", self.name),
        }
    }

    fn show_panel(&mut self, panel: Panel, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel == Panel::Token {
            self.wipe_token(window, cx);
        }
        self.panel = panel;
        self.focus_pending = panel == Panel::Token;
        self.validation_error = None;
        self.action_error = None;
        cx.notify();
    }

    fn panel_button(&self, button: Button, panel: Panel, cx: &Context<Self>) -> Button {
        button
            .disabled(self.busy.is_some())
            .on_click(cx.listener(move |view, _, window, cx| view.show_panel(panel, window, cx)))
    }

    fn replace_token_button(&self, cx: &Context<Self>) -> Button {
        self.panel_button(
            action_icon(
                "telegram-replace-token",
                KitIcon::KeyRound,
                "Replace bot token",
            ),
            Panel::Token,
            cx,
        )
    }

    fn pair_button(&self, button: Button, cx: &Context<Self>) -> Button {
        button
            .disabled(self.busy.is_some() || !self.app_state.read(cx).server_status.is_ready())
            .on_click(cx.listener(|view, _, _, cx| view.act(Action::Pair, cx)))
    }

    fn footer(&self, cx: &Context<Self>) -> Option<Div> {
        let ready = self.app_state.read(cx).server_status.is_ready();
        let busy = self.busy.is_some();
        let row = h_flex().w_full().items_center().gap_2();
        let Some(status) = self.status.as_ref() else {
            return self.load_error.as_ref().map(|_| {
                row.justify_end().child(
                    secondary_button("telegram-retry")
                        .label("Try again")
                        .disabled(!ready)
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.load_error = None;
                            view.load(cx);
                            cx.notify();
                        })),
                )
            });
        };
        let cancel = self.panel_button(
            secondary_button("telegram-cancel").label("Cancel"),
            Panel::Overview,
            cx,
        );
        let primary = primary_button("telegram-next");
        Some(match self.active_panel()? {
            Panel::Token => row
                .when(!status.token_configured, |row| {
                    row.child(
                        ghost_button("telegram-botfather")
                            .label("Open BotFather")
                            .icon(IconName::ExternalLink)
                            .on_click(|_, _, cx| cx.open_url("https://t.me/BotFather")),
                    )
                })
                .child(div().flex_1())
                .when(status.token_configured, |row| row.child(cancel))
                .child(
                    primary
                        .label(submit_label(status.token_configured, busy))
                        .disabled(busy || !ready)
                        .on_click(cx.listener(|view, _, _, cx| view.act(Action::Connect, cx))),
                ),
            Panel::Disconnect => row.justify_end().child(cancel).child(
                destructive_button("telegram-disconnect-confirm")
                    .label(if busy {
                        "Disconnecting…"
                    } else {
                        "Disconnect"
                    })
                    .disabled(busy || !ready)
                    .on_click(cx.listener(|view, _, _, cx| view.act(Action::Disconnect, cx))),
            ),
            Panel::Overview => {
                let connected = status.state == "connected";
                let disconnect = action_icon(
                    "telegram-disconnect",
                    KitIcon::Unplug,
                    "Disconnect Telegram",
                );
                let row = row
                    .justify_end()
                    .when(!connected && !status.can_enable(), |row| {
                        row.child(self.replace_token_button(cx))
                    })
                    .child(self.panel_button(disconnect, Panel::Disconnect, cx));
                if status.can_enable() {
                    row.child(
                        primary
                            .label(if self.busy == Some(Action::Enable) {
                                "Enabling…"
                            } else {
                                "Enable Telegram"
                            })
                            .disabled(busy || !ready)
                            .on_click(cx.listener(|view, _, _, cx| view.act(Action::Enable, cx))),
                    )
                } else if !connected && pair_command(status).is_none() {
                    row.child(self.pair_button(primary.label(pair_label(status.paired, busy)), cx))
                } else {
                    row.when_some(
                        status.bot_username.as_deref().and_then(bot_link),
                        |row, url| {
                            row.child(
                                primary
                                    .label("Open chat")
                                    .disabled(busy)
                                    .on_click(move |_, _, cx| cx.open_url(&url)),
                            )
                        },
                    )
                }
            }
        })
    }

    fn token_field(&self, replacing: bool, rush: &RushTheme) -> Div {
        v_flex()
            .w_full()
            .gap_1p5()
            .child(section_heading(div()).child(if replacing {
                "New bot token"
            } else {
                "Bot token"
            }))
            .child(
                field_control(Input::new(&self.token_input))
                    .mask_toggle()
                    .disabled(self.busy.is_some()),
            )
            .child(match self.validation_error {
                Some(err) => error_line(err, rush),
                None if replacing => {
                    note("If you change the token, you’ll need to pair again.", rush)
                }
                None => note("Send /newbot to @BotFather.", rush),
            })
    }

    fn overview(&self, status: &TelegramConnection, rush: &RushTheme, cx: &Context<Self>) -> Div {
        let handle = status.bot_username.as_deref().filter(|u| !u.is_empty());
        let body = v_flex().w_full().gap_2();
        let renew_code = || {
            self.pair_button(
                action_icon(
                    "telegram-renew-code",
                    KitIcon::RefreshCw,
                    "Generate a new pairing code",
                )
                .loading(self.busy == Some(Action::Pair)),
                cx,
            )
        };
        match status.state.as_str() {
            "pairing" => {
                let Some(command) = pair_command(status) else {
                    return body.child("Pairing code expired.");
                };
                let recipient = handle
                    .map(|u| format!("@{u}"))
                    .unwrap_or_else(|| "your bot".into());
                body.child(format!("Send this in a private chat with {recipient}."))
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .gap_2()
                            .rounded(RADIUS_MD)
                            .bg(rush.item)
                            .pl_3()
                            .pr_1p5()
                            .py_1p5()
                            .child(div().flex_1().font_family(MONO_FONT_FAMILY).child(command))
                            .child(renew_code())
                            .child(
                                action_icon(
                                    "telegram-copy-command",
                                    if self.copied {
                                        KitIcon::Check
                                    } else {
                                        KitIcon::Copy
                                    },
                                    if self.copied {
                                        "Pairing command copied"
                                    } else {
                                        "Copy pairing command"
                                    },
                                )
                                .disabled(self.busy.is_some())
                                .on_click(cx.listener(|view, _, _, cx| view.copy_command(cx))),
                            ),
                    )
            }
            "connected" | "disconnected" => {
                let detail = |label: &'static str, value: String, action: Option<Button>| {
                    let value = SharedString::from(value);
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .w(px(88.0))
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .text_color(rush.text_muted)
                                .child(label),
                        )
                        .child(
                            div()
                                .id(label)
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .child(value.clone())
                                .tooltip(move |window, cx| {
                                    Tooltip::new(value.clone()).build(window, cx)
                                }),
                        )
                        .when_some(action, |row, button| row.child(button.flex_shrink_0()))
                };
                let bot = handle
                    .map(|u| format!("@{u}"))
                    .unwrap_or_else(|| self.name.clone());
                let body =
                    body.gap_1p5()
                        .child(detail("Bot", bot, Some(self.replace_token_button(cx))));
                if status.can_enable() {
                    return body
                        .child(detail("Private chat", paired_chat(status), None))
                        .child(note(
                            "If this bot is running elsewhere, stop it there first.",
                            rush,
                        ));
                }
                let generating = self.busy == Some(Action::Pair);
                let pair = self.pair_button(
                    action_icon(
                        "telegram-pair-chat",
                        KitIcon::Link,
                        pair_label(status.paired, generating),
                    )
                    .loading(generating),
                    cx,
                );
                body.child(detail("Private chat", paired_chat(status), Some(pair)))
            }
            _ => body
                .child(error_line(
                    status
                        .last_error
                        .as_deref()
                        .filter(|e| !e.trim().is_empty())
                        .unwrap_or("Telegram needs to reconnect."),
                    rush,
                ))
                .when(pair_command(status).is_some(), |body| {
                    body.child(h_flex().child(renew_code()))
                }),
        }
    }
}

impl Render for TelegramDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.clear_token {
            self.wipe_token(window, cx);
        }
        let rush = *cx.rush_theme();
        let body = v_flex()
            .w_full()
            .gap_2()
            .text_size(TYPE_SECONDARY)
            .line_height(px(18.0))
            .text_color(rush.text);
        let (Some(panel), Some(status)) = (self.active_panel(), self.status.as_ref()) else {
            return match self.load_error.as_deref() {
                Some(err) => body.child(error_line(err, &rush)),
                None => body.child(note("Checking connection…", &rush)),
            };
        };
        let body = match panel {
            Panel::Token => {
                if self.focus_pending && self.busy.is_none() {
                    self.focus_pending = false;
                    self.token_input
                        .update(cx, |input, cx| input.focus(window, cx));
                }
                body.child(self.token_field(status.token_configured, &rush))
            }
            Panel::Overview => body.child(self.overview(status, &rush, cx)),
            Panel::Disconnect => body.child(format!(
                "This removes the saved token and stops {} from replying on Telegram.",
                self.name
            )),
        };
        body.when_some(self.action_error.as_deref(), |el, err| {
            el.child(error_line(err, &rush))
        })
    }
}
