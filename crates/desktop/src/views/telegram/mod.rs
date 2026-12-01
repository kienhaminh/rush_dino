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

use gpui::{
    App, AppContext as _, ClipboardItem, Context, Entity, IntoElement, ParentElement, Render,
    SharedString, Styled, Subscription, Task, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable, Icon, IconName, Sizable as _, WindowExt as _, h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use crate::client::{ApiClient, ApiError};
use crate::fonts::MONO_FONT_FAMILY;
use crate::state::AppState;
use crate::theme::{
    ActiveRushTheme, RADIUS_MD, RADIUS_PILL, RushTheme, TYPE_MICRO, TYPE_SECONDARY,
    destructive_button, ghost_button, primary_button, secondary_button,
};

use self::model::{
    TelegramConnection, bot_link, pair_command, pair_label, paired_line,
    submit_label, validate_token,
};

/// How often the dialog re-reads the status while it waits for the pairing message.
const PAIRING_POLL: Duration = Duration::from_millis(2500);
const DIALOG_WIDTH: f32 = 480.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Connect,
    Pair,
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
    show_token: bool,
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
    /// Disconnect asks once in place before the token is removed.
    confirm_disconnect: bool,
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
    let title: SharedString = format!("Telegram · {name}").into();
    let dialog = cx.new(|cx| TelegramDialog::new(app_state, agent_id, name, window, cx));
    window.open_dialog(cx, move |d, _, cx| {
        // Rebuilt every frame: while a request runs, Escape, the backdrop and × cannot close
        // the dialog, so its result (or error) is never lost.
        let busy = dialog.read(cx).busy.is_some();
        let on_close = dialog.clone();
        let guard_cancel = dialog.clone();
        let guard_ok = dialog.clone();
        d.title(title.clone())
            .w(px(DIALOG_WIDTH))
            .child(dialog.clone())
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
            // Snapshot runs do not advance time, so the entrance would never finish.
            .when(cfg!(feature = "visual-snapshot"), |d| {
                d.entrance(gpui_component::dialog::DialogEntrance::None)
            })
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
        let token_input = cx.new(|cx| InputState::new(window, cx).masked(true));
        let submit_on_enter = cx.subscribe(&token_input, |this, _, event: &InputEvent, cx| {
            match event {
                InputEvent::PressEnter { .. } => this.act(Action::Connect, cx),
                InputEvent::Change if this.validation_error.is_some() => {
                    this.validation_error = None;
                    cx.notify();
                }
                _ => {}
            }
        });
        let mut dialog = Self {
            app_state,
            agent_id,
            name,
            token_input,
            show_token: false,
            clear_token: false,
            status: None,
            load_error: None,
            action_error: None,
            validation_error: None,
            busy: None,
            generation: 0,
            copied: false,
            confirm_disconnect: false,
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

    fn run<F>(&self, cx: &mut Context<Self>, fut: F, on_done: impl FnOnce(&mut Self, Result<TelegramConnection, ApiError>, &mut Context<Self>) + 'static)
    where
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
            self.load_error = Some("The local server is not connected.".to_owned());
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
        if model::enter_submits(self.status.is_some(), self.busy.is_some()) {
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
            Action::Pair | Action::Disconnect => None,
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
                match (action, token) {
                    (Action::Connect, Some(token)) => api.connect_agent_telegram(&agent_id, &token).await,
                    (Action::Pair, _) => api.pair_agent_telegram(&agent_id).await,
                    _ => api.disconnect_agent_telegram(&agent_id).await,
                }
            },
            move |view, result, cx| {
                view.busy = None;
                if action == Action::Disconnect {
                    view.confirm_disconnect = false;
                }
                match result {
                    Ok(status) => {
                        view.status = Some(status);
                        if matches!(action, Action::Connect | Action::Disconnect) {
                            view.clear_token = true;
                        }
                        view.app_state.update(cx, |s, cx| s.refresh_telegram(cx));
                    }
                    Err(err) => view.action_error = Some(err.message),
                }
            },
        );
    }

    fn wipe_token(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.token_input
            .update(cx, |input, cx| input.set_value("", window, cx));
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
            cx.background_executor().timer(Duration::from_secs(2)).await;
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

fn status_dot(color: gpui::Hsla) -> gpui::Div {
    div().size(px(7.0)).flex_shrink_0().rounded(RADIUS_PILL).bg(color)
}

impl Render for TelegramDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.clear_token {
            self.wipe_token(window, cx);
        }
        let rush = *cx.rush_theme();
        let ready = self.app_state.read(cx).server_status.is_ready();
        let status = self.status.clone();
        let token_configured = status.as_ref().is_some_and(|s| s.token_configured);
        let paired = status.as_ref().is_some_and(|s| s.paired);
        let busy = self.busy.is_some() || !ready;
        let handle = status
            .as_ref()
            .and_then(|s| s.bot_username.clone())
            .filter(|u| !u.is_empty());

        let mut body = v_flex().w_full().gap_4().text_size(TYPE_SECONDARY);

        if let Some(err) = self.action_error.as_deref() {
            body = body.child(error_line(err, &rush));
        }
        // Until the status is known the form stays hidden: a failed first read must not
        // offer "Connect" for a bot that already has a token.
        if status.is_none() {
            return match self.load_error.as_deref() {
                None => body.child(note("Loading Telegram status…", &rush)),
                Some(err) => body.child(error_line(err, &rush)).child(
                    h_flex().child(
                        secondary_button("telegram-retry")
                            .small()
                            .label("Try again")
                            .disabled(!ready)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.load_error = None;
                                this.load(cx);
                                cx.notify();
                            })),
                    ),
                ),
            };
        }
        if self.focus_pending {
            self.focus_pending = false;
            self.token_input.update(cx, |input, cx| input.focus(window, cx));
        }
        if let Some(s) = status.as_ref().filter(|s| s.state == "error")
            && let Some(err) = s.last_error.as_deref().filter(|e| !e.trim().is_empty())
        {
            body = body.child(error_line(err, &rush));
        }

        if let Some(s) = status.as_ref().filter(|s| s.state == "connected") {
            body = body.child(
                h_flex()
                    .w_full()
                    .px_3()
                    .py_2p5()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .rounded(RADIUS_MD)
                    .bg(rush.fill)
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(status_dot(rush.success_fill))
                            .child(
                                div()
                                    .text_size(TYPE_SECONDARY)
                                    .text_color(rush.text)
                                    .child("Connected"),
                            )
                            .when_some(handle.clone(), |this, h| {
                                this.child(
                                    div()
                                        .text_size(TYPE_SECONDARY)
                                        .text_color(rush.text_muted)
                                        .child(format!("@{h}")),
                                )
                            }),
                    )
                    .child(note(paired_line(s), &rush)),
            );
        }

        if let Some(s) = status.as_ref().filter(|s| s.state == "pairing") {
            let command = pair_command(s);
            let link = handle.as_deref().and_then(bot_link);
            let mut card = v_flex()
                .w_full()
                .px_3()
                .py_3()
                .gap_3()
                .rounded(RADIUS_MD)
                .bg(rush.fill)
                .child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .justify_between()
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(status_dot(rush.attention_fill))
                                .child(
                                    div()
                                        .text_size(TYPE_SECONDARY)
                                        .text_color(rush.text)
                                        .child("Waiting for private Telegram message"),
                                ),
                        )
                );
            if let Some((url, h)) = link.zip(handle.clone()) {
                card = card.child(
                    h_flex().child(
                        ghost_button("telegram-open-bot")
                            .small()
                            .icon(IconName::ExternalLink)
                            .label(format!("Open @{h} in Telegram"))
                            .on_click(move |_, _, cx| cx.open_url(&url)),
                    ),
                );
            }
            card = match command {
                Some(cmd) => card.child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .font_family(MONO_FONT_FAMILY)
                                .text_size(TYPE_MICRO)
                                .text_color(rush.text)
                                .child(cmd),
                        )
                        .child(
                            secondary_button("telegram-copy-command")
                                .small()
                                .icon(if self.copied {
                                    IconName::Check
                                } else {
                                    IconName::Copy
                                })
                                .label(if self.copied { "Copied" } else { "Copy command" })
                                .on_click(cx.listener(|this, _, _, cx| this.copy_command(cx))),
                        ),
                ),
                None => card.child(note(
                    "The previous pairing code expired. Generate a new code to pair your Telegram chat.",
                    &rush,
                )),
            };
            card = card.child(note(
                format!(
                    "Open a private chat with your bot in Telegram and send this command. Only the paired private chat can message {}.",
                    self.name
                ),
                &rush,
            ));
            body = body.child(card);
        }

        let field = v_flex()
            .w_full()
            .gap_1p5()
            .child(
                div()
                    .text_size(TYPE_SECONDARY)
                    .text_color(rush.text)
                    .child(if token_configured {
                        "Replace bot token"
                    } else {
                        "Bot token"
                    }),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(Input::new(&self.token_input).small()))
                    .child(
                        secondary_button("telegram-show-token")
                            .small()
                            .label(if self.show_token { "Hide" } else { "Show" })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.show_token = !this.show_token;
                                let masked = !this.show_token;
                                this.token_input
                                    .update(cx, |input, cx| input.set_masked(masked, window, cx));
                                cx.notify();
                            })),
                    ),
            )
            .child(note(
                "Create a bot with @BotFather in Telegram, copy the token (for example 123456:ABC...), and paste it here.",
                &rush,
            ))
            .when_some(self.validation_error, |this, err| this.child(error_line(err, &rush)));

        let mut actions = h_flex().w_full().gap_2().flex_wrap().child(
            primary_button("telegram-connect")
                .small()
                .label(submit_label(
                    token_configured,
                    self.busy == Some(Action::Connect),
                ))
                .disabled(busy)
                .on_click(cx.listener(|this, _, _, cx| this.act(Action::Connect, cx))),
        );
        if token_configured {
            actions = actions
                .child(
                    secondary_button("telegram-pair")
                        .small()
                        .label(pair_label(paired, self.busy == Some(Action::Pair)))
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, _, cx| this.act(Action::Pair, cx))),
                )
                .when(!self.confirm_disconnect, |this| {
                    this.child(
                        destructive_button("telegram-disconnect")
                            .small()
                            .label("Disconnect")
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.confirm_disconnect = true;
                                cx.notify();
                            })),
                    )
                });
        }
        let confirm = (token_configured && self.confirm_disconnect).then(|| {
            v_flex()
                .w_full()
                .gap_2()
                .p_3()
                .rounded(RADIUS_MD)
                .bg(rush.danger_surface)
                .child(note(
                    "Disconnect this bot from Telegram? It stops answering there and its saved token is removed. You can connect it again with a token.",
                    &rush,
                ))
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            destructive_button("telegram-disconnect-confirm")
                                .small()
                                .label(if self.busy == Some(Action::Disconnect) {
                                    "Disconnecting…"
                                } else {
                                    "Disconnect"
                                })
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.act(Action::Disconnect, cx)
                                })),
                        )
                        .child(
                            secondary_button("telegram-disconnect-keep")
                                .small()
                                .label("Keep it")
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.confirm_disconnect = false;
                                    cx.notify();
                                })),
                        ),
                )
        });

        body.child(field).child(actions).children(confirm)
    }
}
