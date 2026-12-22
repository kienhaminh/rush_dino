use std::time::{Duration, Instant};

use gpui::{
    AppContext as _, ClipboardItem, Context, Entity, Focusable as _, InteractiveElement,
    IntoElement, ParentElement, SharedString, Styled, Subscription, Task, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable, Sizable as _, WindowExt as _,
    dialog::Dialog,
    h_flex,
    input::{Input, InputEvent, InputState},
    spinner::Spinner,
    v_flex,
};

use gpui_kit_assets::IconName as KitIcon;

use crate::client::connect_code::ConnectCode;
use crate::client::discovery::{self, FoundServer};
use crate::client::keychain::SECRET_STORE_LABEL;
use crate::client::pairing::{self, ActivePairing, ConnectedServer, PairingPollResult};
use crate::client::profiles::{ServerKind, ServerProfile, normalize_server_url};
use crate::fonts::MONO_FONT_FAMILY;
use crate::state::{AppState, ServerStatus};
use crate::theme::TypeScale as _;
use crate::theme::error_line;
use crate::theme::{
    ActiveRushTheme, DialogWidth, DotTone, NOTE_HIDE_AFTER, RushTheme, TYPE_MICRO, TYPE_SECONDARY,
    TYPE_TITLE, ThemeButton, detail_heading, detail_list, dialog_footer, dialog_frame,
    dialog_title, field_control, ghost_button, primary_button, secondary_button,
};

const PAIR_POLL_INTERVAL: Duration = Duration::from_secs(2);

#[cfg(feature = "visual-snapshot")]
pub mod snapshot {
    use std::cell::RefCell;

    thread_local! {
        static MOCK_DISCOVERY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        static WAITING_CODE: RefCell<Option<(String, String)>> = const { RefCell::new(None) };
        static ERROR: RefCell<Option<String>> = const { RefCell::new(None) };
    }

    pub fn set_mock_discovery(enabled: bool) {
        MOCK_DISCOVERY.set(enabled);
    }

    pub(super) fn mock_discovery() -> bool {
        MOCK_DISCOVERY.get()
    }

    pub fn set_waiting(fixture: Option<(String, String)>) {
        WAITING_CODE.with(|f| *f.borrow_mut() = fixture);
    }

    pub(super) fn current_waiting() -> Option<(String, String)> {
        WAITING_CODE.with(|f| f.borrow().clone())
    }

    /// The form's error line, as a failed connect would leave it.
    pub fn set_error(fixture: Option<String>) {
        ERROR.with(|f| *f.borrow_mut() = fixture);
    }

    pub(super) fn current_error() -> Option<String> {
        ERROR.with(|f| f.borrow().clone())
    }
}

enum PairPhase {
    Idle,
    Starting,
    Waiting {
        pairing: ActivePairing,
        started_at: Instant,
        copied: bool,
    },
    Error(String),
}

/// Looking for RushDino servers on the tailnet.
enum Discovery {
    Idle,
    Searching,
    Found(Vec<FoundServer>),
    Error(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Method {
    Local,
    Remote,
    Tailscale,
}

pub struct ServerConnectView {
    app_state: Entity<AppState>,
    show_recovery: bool,
    review_tailnet: bool,
    code_input: Entity<InputState>,
    url_input: Entity<InputState>,
    tailnet_input: Entity<InputState>,
    device_name_input: Entity<InputState>,
    method: Option<Method>,
    copied_command: Option<&'static str>,
    phase: PairPhase,
    discovery: Discovery,
    /// A used connect code is cleared at the next render (clearing needs the window).
    clear_code: bool,
    /// The server being connected to was paired by this form, so its Connect button is busy.
    form_connecting: bool,
    poll_task: Option<Task<()>>,
    code_attempt: Option<(String, Option<String>, ed25519_dalek::SigningKey)>,
    _subscriptions: Vec<Subscription>,
}

impl ServerConnectView {
    pub(crate) fn open(
        app_state: Entity<AppState>,
        window: &mut Window,
        cx: &mut gpui::App,
    ) -> Entity<Self> {
        let view = cx.new(|cx| Self::new(app_state, window, cx));
        let form = view.clone();
        window.open_dialog(cx, move |dialog, window, cx| {
            form.update(cx, |this, cx| this.dialog(dialog, window, cx))
        });
        view
    }

    fn new(app_state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let code_input = cx.new(|cx| InputState::new(window, cx).placeholder("rdc1-…"));
        let url_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("https://rushdino.example.com"));
        let tailnet_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("https://server.your-network.ts.net")
        });
        let env_device_name = pairing::default_device_name_from_env();
        let initial_default = env_device_name
            .clone()
            .unwrap_or_else(|| "RushDino Desktop".to_owned());
        let device_name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("MacBook Pro")
                .default_value(initial_default.clone())
        });
        if env_device_name.is_none() {
            let runtime = app_state.read(cx).runtime().clone();
            cx.spawn_in(window, async move |this, cx| {
                let (tx, rx) = tokio::sync::oneshot::channel();
                runtime.spawn_blocking(move || {
                    let _ = tx.send(pairing::default_device_name());
                });
                let Ok(resolved) = rx.await else {
                    return;
                };
                if resolved == initial_default {
                    return;
                }
                let _ = this.update_in(cx, |view, window, cx| {
                    let untouched = view.device_name_input.read(cx).value() == initial_default
                        && !view.device_name_input.focus_handle(cx).is_focused(window);
                    if untouched {
                        view.device_name_input.update(cx, |input, cx| {
                            input.set_value(resolved, window, cx);
                        });
                    }
                });
            })
            .detach();
        }

        // A pasted code carries the server address: fill it in.
        let code_sub = cx.subscribe_in(
            &code_input,
            window,
            |this, input, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => this.start_pair(cx),
                InputEvent::Change => {
                    if matches!(this.phase, PairPhase::Error(_)) {
                        this.phase = PairPhase::Idle;
                    }
                    let pasted = ConnectCode::parse(&input.read(cx).value());
                    if let Some(url) = pasted.and_then(|code| code.url) {
                        this.url_input.update(cx, |field, cx| {
                            if field.value() != url {
                                field.set_value(url, window, cx);
                            }
                        });
                    }
                    cx.notify();
                }
                _ => {}
            },
        );
        let mut subscriptions = vec![code_sub];
        for input in [&url_input, &tailnet_input, &device_name_input] {
            subscriptions.push(cx.subscribe(
                input,
                |this, _, event: &InputEvent, cx| match event {
                    InputEvent::PressEnter { .. } => this.start_pair(cx),
                    InputEvent::Change => {
                        if matches!(this.phase, PairPhase::Error(_)) {
                            this.phase = PairPhase::Idle;
                        }
                        cx.notify();
                    }
                    _ => {}
                },
            ));
        }
        let state_sub = cx.observe(&app_state, |this, state, cx| {
            let s = state.read(cx);
            let showing = s.connection_chooser_visible();
            if !showing {
                this.method = None;
                this.discovery = Discovery::Idle;
                this.poll_task = None;
                if matches!(this.phase, PairPhase::Waiting { .. } | PairPhase::Starting) {
                    this.phase = PairPhase::Idle;
                }
            }
            if showing {
                cx.notify();
            }
        });

        subscriptions.push(state_sub);
        Self {
            review_tailnet: false,
            show_recovery: interrupted(app_state.read(cx)).is_some()
                || app_state.read(cx).reconnecting(),
            app_state,
            code_input,
            url_input,
            tailnet_input,
            device_name_input,
            method: None,
            copied_command: None,
            phase: PairPhase::Idle,
            discovery: Discovery::Idle,
            clear_code: false,
            form_connecting: false,
            poll_task: None,
            code_attempt: None,
            _subscriptions: subscriptions,
        }
    }

    fn tailscale(&self) -> bool {
        self.method == Some(Method::Tailscale)
    }

    // Discovery and code-based setup keep independent drafts. A hidden connect
    // code can include its own URL and must never override a Tailscale selection.
    fn address_input(&self) -> &Entity<InputState> {
        if self.tailscale() {
            &self.tailnet_input
        } else {
            &self.url_input
        }
    }

    fn has_code(&self, cx: &Context<Self>) -> bool {
        !self.tailscale() && !self.code_input.read(cx).value().trim().is_empty()
    }

    /// With a connect code: registers this desktop's key at once. Without one: starts a
    /// 6-character pairing that someone approves on the server.
    fn start_pair(&mut self, cx: &mut Context<Self>) {
        if matches!(self.phase, PairPhase::Starting | PairPhase::Waiting { .. })
            || self.app_state.read(cx).pending_connect.is_some()
        {
            return;
        }
        #[cfg(target_os = "macos")]
        self.app_state
            .update(cx, |state, _| state.cancel_local_attempt());
        if self.tailscale() {
            if !self.review_tailnet {
                self.find_servers(cx);
                return;
            }
            if self.tailnet_input.read(cx).value().trim().is_empty() {
                return;
            }
        }
        let code = if !self.has_code(cx) {
            None
        } else {
            match ConnectCode::parse(&self.code_input.read(cx).value()) {
                Some(code) => Some(code),
                None => {
                    self.phase = PairPhase::Error(
                        "This connect code is incomplete. Copy the whole code from your server."
                            .to_owned(),
                    );
                    cx.notify();
                    return;
                }
            }
        };
        let raw_url = code
            .as_ref()
            .and_then(|code| code.url.clone())
            .unwrap_or_else(|| self.address_input().read(cx).value().to_string());
        let base_url = match normalize_server_url(&raw_url) {
            Ok(url) => url,
            Err(message) => {
                self.phase = PairPhase::Error(message.to_owned());
                cx.notify();
                return;
            }
        };
        let device_name = self.device_name_input.read(cx).value().to_string();

        self.poll_task = None;
        self.phase = PairPhase::Starting;
        cx.notify();

        let runtime = self.app_state.read(cx).runtime().clone();
        if let Some(code) = code {
            let key = if let Some((url, pin, key)) = &self.code_attempt
                && url == &base_url
                && pin == &code.cert_sha256
            {
                key.clone()
            } else {
                match self
                    .app_state
                    .read(cx)
                    .saved_device_key(&base_url, code.cert_sha256.as_deref())
                {
                    Ok(key) => key.unwrap_or_else(crate::client::credential::new_device_key),
                    Err(error) => {
                        self.phase = PairPhase::Error(error);
                        cx.notify();
                        return;
                    }
                }
            };
            self.code_attempt = Some((base_url.clone(), code.cert_sha256.clone(), key.clone()));
            cx.spawn(async move |this, cx| {
                let (tx, rx) = tokio::sync::oneshot::channel();
                let url = base_url.clone();
                runtime.spawn(async move {
                    let res = pairing::connect_with_device_key(
                        &url,
                        &code.token,
                        code.cert_sha256.as_deref(),
                        &device_name,
                        key,
                    )
                    .await;
                    let _ = tx.send(res);
                });
                let Ok(result) = rx.await else {
                    return;
                };
                let _ = this.update(cx, |view, cx| {
                    view.phase = match result {
                        Ok(connected) => match view.save_server(connected, base_url, cx) {
                            Ok(()) => {
                                view.code_attempt = None;
                                view.clear_code = true;
                                PairPhase::Idle
                            }
                            Err(err) => PairPhase::Error(err),
                        },
                        Err(message) => PairPhase::Error(message),
                    };
                    cx.notify();
                });
            })
            .detach();
            return;
        }
        cx.spawn(async move |this, cx| {
            let (tx, rx) = tokio::sync::oneshot::channel();
            runtime.spawn(async move {
                let res = pairing::start_pairing(&base_url, &device_name).await;
                let _ = tx.send(res);
            });
            let Ok(result) = rx.await else {
                return;
            };
            let _ = this.update(cx, |view, cx| {
                match result {
                    Ok(active) => {
                        view.phase = PairPhase::Waiting {
                            pairing: active.clone(),
                            started_at: Instant::now(),
                            copied: false,
                        };
                        view.poll_task = Some(view.spawn_poll_loop(active, cx));
                    }
                    Err(message) => {
                        view.phase = PairPhase::Error(message);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn spawn_poll_loop(&self, active: ActivePairing, cx: &mut Context<Self>) -> Task<()> {
        let app_state = self.app_state.clone();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(PAIR_POLL_INTERVAL).await;
                let runtime = app_state.read_with(cx, |s, _| s.runtime().clone());
                let poll_target = active.clone();
                let (tx, rx) = tokio::sync::oneshot::channel();
                runtime.spawn(async move {
                    let res = pairing::poll_pairing(&poll_target).await;
                    let _ = tx.send(res);
                });
                let Ok(poll_result) = rx.await else {
                    break;
                };

                let mut done = false;
                let alive = this.update(cx, |view, cx| {
                    let same_request = matches!(
                        &view.phase,
                        PairPhase::Waiting { pairing, .. } if pairing.request_id == active.request_id
                    );
                    if !same_request {
                        done = true;
                        return;
                    }
                    match poll_result {
                        Ok(PairingPollResult::Pending) => {}
                        Ok(PairingPollResult::Denied) => {
                            done = true;
                            view.poll_task = None;
                            view.phase = PairPhase::Error(
                                "Pairing request was denied on the server.".to_owned(),
                            );
                        }
                        Ok(PairingPollResult::ExpiredOrUnauthorized) => {
                            done = true;
                            view.poll_task = None;
                            view.phase = PairPhase::Error(
                                "Pairing code expired. Start a new pairing request.".to_owned(),
                            );
                        }
                        Ok(PairingPollResult::Approved(connected)) => {
                            done = true;
                            view.poll_task = None;
                            let saved = view.save_server(connected, active.base_url.clone(), cx);
                            view.phase = match saved {
                                Ok(()) => PairPhase::Idle,
                                Err(err) => PairPhase::Error(err),
                            };
                        }
                        Err(err) => {
                            done = true;
                            view.poll_task = None;
                            view.phase = PairPhase::Error(err);
                        }
                    }
                    cx.notify();
                });

                if alive.is_err() || done {
                    break;
                }
            }
        })
    }

    /// Saves the server that accepted this desktop and starts connecting to it; the dialog
    /// closes once it answers.
    fn save_server(
        &mut self,
        connected: ConnectedServer,
        base_url: String,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let saved = self.app_state.update(cx, |state, cx| {
            state.complete_remote_pairing(
                connected.server_name,
                base_url,
                &connected.credential,
                connected.cert_sha256,
                cx,
            )
        });
        self.form_connecting = saved.is_ok();
        saved
    }

    fn find_servers(&mut self, cx: &mut Context<Self>) {
        if matches!(self.discovery, Discovery::Searching) {
            return;
        }
        #[cfg(feature = "visual-snapshot")]
        if snapshot::mock_discovery() {
            self.discovery = Discovery::Found(vec![FoundServer {
                name: "Studio".into(),
                url: "https://studio.example.ts.net".into(),
            }]);
            cx.notify();
            return;
        }
        self.discovery = Discovery::Searching;
        cx.notify();
        let runtime = self.app_state.read(cx).runtime().clone();
        cx.spawn(async move |this, cx| {
            let (tx, rx) = tokio::sync::oneshot::channel();
            runtime.spawn(async move {
                let _ = tx.send(discovery::find_tailnet_servers().await);
            });
            let result = rx.await.unwrap_or_else(|_| {
                Err("Search stopped. Try again or enter the server address.".to_owned())
            });
            let _ = this.update(cx, |view, cx| {
                if !matches!(view.discovery, Discovery::Searching) {
                    return;
                }
                view.discovery = match result {
                    Ok(found) => Discovery::Found(found),
                    Err(message) => Discovery::Error(message),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn cancel_pair(&mut self, cx: &mut Context<Self>) {
        self.poll_task = None;
        self.phase = PairPhase::Idle;
        cx.notify();
    }

    fn copy_approve_command(&mut self, code: &str, cx: &mut Context<Self>) {
        let cmd = format!("rushdino pair approve {code}");
        cx.write_to_clipboard(ClipboardItem::new_string(cmd));
        if let PairPhase::Waiting { copied, .. } = &mut self.phase {
            *copied = true;
        }
        let code = code.to_owned();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(NOTE_HIDE_AFTER).await;
            let _ = this.update(cx, |view, cx| {
                if let PairPhase::Waiting {
                    pairing, copied, ..
                } = &mut view.phase
                    && pairing.code == code
                {
                    *copied = false;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
}

impl ServerConnectView {
    fn dialog(&mut self, dialog: Dialog, window: &mut Window, cx: &mut Context<Self>) -> Dialog {
        if std::mem::take(&mut self.clear_code) {
            self.code_input
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        let rush = *cx.rush_theme();
        let state = self.app_state.read(cx);
        let can_close = !matches!(state.server_status, ServerStatus::Unconfigured);
        let saved_profiles: Vec<_> = state
            .saved_servers
            .profiles
            .iter()
            .filter(|p| !cfg!(target_os = "macos") || p.kind != ServerKind::Local)
            .cloned()
            .collect();
        let reconnecting = state.reconnecting();
        // A server being reached keeps the dialog open; the server in use runs until then.
        let connecting = state.pending_connect.is_some();
        if !connecting {
            self.form_connecting = false;
        }
        let form_connecting = self.form_connecting;
        let pairing_busy = matches!(self.phase, PairPhase::Starting | PairPhase::Waiting { .. });
        let recovery = interrupted(state);
        let recovering = recovery.is_some() || reconnecting;
        self.show_recovery &= recovering;
        let show_recovery = self.show_recovery;
        #[cfg(target_os = "macos")]
        let local_available = state.local_discovered.is_some();
        #[cfg(target_os = "macos")]
        let local_busy = state.local_connecting;
        #[cfg(not(target_os = "macos"))]
        let local_available = state.local_binary_available;
        // Off macOS this computer's server starts from the dialog, which waits for it.
        #[cfg(not(target_os = "macos"))]
        let local_busy = state.reconnecting()
            && state
                .active_server
                .as_ref()
                .is_some_and(|s| s.kind == ServerKind::Local);

        let local_error = state
            .last_error
            .clone()
            .filter(|e| Some(e.as_str()) != recovery);
        let preferred = state
            .active_server
            .as_ref()
            .map(|s| s.kind)
            .or_else(|| state.saved_servers.active_profile().map(|p| p.kind));
        #[cfg(feature = "visual-snapshot")]
        if snapshot::current_waiting().is_some() {
            self.method = Some(Method::Tailscale);
        }
        let method = self.method.unwrap_or(match preferred {
            Some(ServerKind::Local) => Method::Local,
            Some(ServerKind::Remote) => Method::Remote,
            None if !saved_profiles.is_empty()
                || (!cfg!(target_os = "macos") && !local_available) =>
            {
                Method::Remote
            }
            None => Method::Local,
        });
        let busy = local_busy || pairing_busy || connecting;
        #[cfg(target_os = "macos")]
        let local_folder = state.local_data_folder.clone();

        #[cfg(feature = "visual-snapshot")]
        let snapshot_waiting = snapshot::current_waiting();
        #[cfg(not(feature = "visual-snapshot"))]
        let snapshot_waiting: Option<(String, String)> = None;

        let saved_group =
            (!show_recovery && !pairing_busy && !saved_profiles.is_empty()).then(|| {
                render_saved_group(
                    self.app_state.clone(),
                    &saved_profiles,
                    state,
                    recovering,
                    busy,
                    &rush,
                )
            });
        let waiting = match &self.phase {
            PairPhase::Waiting {
                pairing, copied, ..
            } => Some((pairing.code.clone(), *copied)),
            _ => snapshot_waiting
                .as_ref()
                .map(|(_, code)| (code.clone(), false)),
        };
        let title = crate::shell::window_drag(h_flex().id("server-connect-title"))
            .gap_2()
            .items_center()
            .mr_6()
            .child(
                gpui::img(crate::assets::APP_ICON)
                    .size(px(24.0))
                    .rounded(crate::theme::RADIUS_SM),
            )
            .child(dialog_title(if show_recovery {
                "Reconnect to RushDino"
            } else {
                "Connect to RushDino"
            }));
        // Leaving while a server is being reached drops that attempt; pairing has its own Cancel.
        let can_dismiss = can_close && !pairing_busy && !local_busy;
        let cancel = self.app_state.clone();
        let enter = cx.entity();
        let frame = dialog_frame(crate::theme::titled(dialog, title), DialogWidth::Large, cx)
            .close_button(can_dismiss)
            .overlay(can_close)
            .overlay_closable(can_dismiss)
            .on_cancel(move |_, _, cx| {
                if can_dismiss {
                    cancel.update(cx, |s, cx| s.close_server_connect(cx));
                }
                // The shell closes the dialog once the chooser is no longer visible.
                false
            })
            .on_ok(move |_, _, cx| {
                if !show_recovery && method != Method::Local && !busy {
                    enter.update(cx, |view, cx| view.start_pair(cx));
                }
                false
            });

        let app = self.app_state.clone();
        let back = ghost_button("server-connect-back")
            .label(if can_close { "Cancel" } else { "Open settings" })
            .disabled(pairing_busy || local_busy)
            .on_click(move |_, _, cx| {
                app.update(cx, |s, cx| {
                    if can_close {
                        s.close_server_connect(cx);
                    } else {
                        s.drop_pending_connect();
                        s.show_server_connect = false;
                        s.navigate(crate::state::NavSection::Settings, cx);
                        cx.notify();
                    }
                })
            });
        if show_recovery {
            let active = state.active_server.as_ref();
            let profile = state.saved_servers.active_profile();
            let name = active
                .map(|s| s.name.as_str())
                .or_else(|| profile.map(|s| s.name.as_str()))
                .unwrap_or("Server");
            let url = active
                .map(|s| s.api_url.as_deref())
                .unwrap_or_else(|| profile.and_then(|s| s.api_url.as_deref()));
            let tailnet = url.is_some_and(discovery::is_tailnet_url);
            let hint = if tailnet {
                "Check that both devices are online on the same Tailscale network."
            } else if preferred == Some(ServerKind::Local) {
                "Check that RushDino is running on this computer."
            } else {
                "Check your network connection and make sure the server is running."
            };
            let app = self.app_state.clone();
            let server = v_flex()
                .w_full()
                .py_3()
                .gap_1()
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(crate::theme::status_dot(
                            if reconnecting {
                                DotTone::Live
                            } else {
                                DotTone::Bad
                            },
                            &rush,
                        ))
                        .child(
                            crate::theme::section_heading(div())
                                .min_w_0()
                                .truncate()
                                .child(name.to_owned()),
                        ),
                )
                .when_some(url, |el, url| {
                    el.child(crate::theme::note(url.to_owned(), &rush).truncate())
                });
            return frame
                .child(
                    v_flex()
                        .w_full()
                        .gap_3()
                        .child(server)
                        // While it reconnects the button says so; the last reason comes back only
                        // if it fails again.
                        .children(recovery.map(|reason| {
                            error_block(
                                &app,
                                &crate::theme::plain_reason(reason),
                                compat_action(&app, Some(reason), cx),
                                &rush,
                            )
                        }))
                        .child(crate::theme::note(hint, &rush)),
                )
                .footer(
                    dialog_footer()
                        .child(
                            secondary_button("connect-other")
                                .label("Other connections")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.show_recovery = false;
                                    if tailnet {
                                        this.method = Some(Method::Tailscale);
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(div().flex_1())
                        .child(back)
                        .child(
                            connect_button("connect-retry", "Reconnect", reconnecting).on_click(
                                move |_, _, cx| app.update(cx, |s, cx| s.reconnect_from_dialog(cx)),
                            ),
                        ),
                );
        }
        let footer = dialog_footer().child(back);
        let panel = match method {
            Method::Remote | Method::Tailscale => {
                render_remote_group(self, &rush, snapshot_waiting, cx)
            }
            Method::Local if local_available => render_local_group(
                #[cfg(target_os = "macos")]
                local_folder.as_deref(),
                &rush,
            ),
            Method::Local => {
                #[cfg(target_os = "macos")]
                let initialized = local_folder.is_some();
                #[cfg(not(target_os = "macos"))]
                let initialized = false;
                v_flex().w_full().gap_3()
                    .child(guide_header("Start a local server", if cfg!(target_os="windows") {"windows"} else if cfg!(target_os="macos") {"macos"} else {"remote"}, &rush))
                    .when(!initialized, |el| el.child(crate::theme::note("Install the RushDino CLI using the setup guide. For a new server, open a terminal and run this once.", &rush))
                        .child(self.command("rushdino init", &rush, cx)))
                    .child(crate::theme::note("Start the server in a terminal on this computer.", &rush))
                    .child(self.command("rushdino start", &rush, cx))
                    .when(cfg!(target_os="macos"), |el| el.child(crate::theme::loading_line("Looking for a local server…", &rush)))
                    .when(!cfg!(target_os="macos"), |el| el.child(crate::theme::note("Reopen RushDino Desktop after installing the CLI.", &rush)))
            }
        };
        let error = local_error.map(|msg| {
            error_block(
                &self.app_state,
                &crate::theme::plain_reason(&msg),
                compat_action(&self.app_state, Some(&msg), cx),
                &rush,
            )
        });

        let body = v_flex()
            .w_full()
            .flex_none()
            .gap_4()
            .when(waiting.is_none(), |body| {
                body.children(error)
                    .children(saved_group)
                    .child(method_choices(method, busy, &rush, cx))
            })
            .child(panel);
        let frame = frame.child(body);
        if let Some((code, copied)) = waiting {
            return frame.footer(
                dialog_footer()
                    .child(
                        ghost_button("server-pair-cancel")
                            .label("Cancel")
                            .on_click(cx.listener(|this, _, _, cx| this.cancel_pair(cx))),
                    )
                    .child(
                        secondary_button("server-pair-copy")
                            .label(if copied { "Copied" } else { "Copy command" })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.copy_approve_command(&code, cx)
                            })),
                    ),
            );
        }

        let footer = match method {
            Method::Local if local_available => {
                let app = self.app_state.clone();
                footer.child(
                    connect_button("server-use-local", "Use local server", local_busy)
                        .disabled(busy)
                        .on_click(move |_, _, cx| app.update(cx, |s, cx| s.use_local_server(cx))),
                )
            }
            Method::Local => footer,
            Method::Tailscale if !self.review_tailnet => footer.child(
                connect_button(
                    "server-find",
                    match self.discovery {
                        Discovery::Idle => "Find servers",
                        Discovery::Searching => "Searching…",
                        _ => "Search again",
                    },
                    pairing_busy,
                )
                .disabled(busy || matches!(self.discovery, Discovery::Searching))
                .on_click(cx.listener(|this, _, _, cx| this.find_servers(cx))),
            ),
            Method::Remote | Method::Tailscale => {
                let label = if self.has_code(cx) {
                    "Connect"
                } else if self.tailscale() {
                    "Request pairing"
                } else {
                    "Pair server"
                };
                let missing =
                    self.tailscale() && self.tailnet_input.read(cx).value().trim().is_empty();
                footer.child(
                    connect_button("server-pair-start", label, pairing_busy || form_connecting)
                        .disabled(busy || missing)
                        .on_click(cx.listener(|this, _, _, cx| this.start_pair(cx))),
                )
            }
        };
        frame.footer(footer)
    }
}

fn interrupted(state: &AppState) -> Option<&str> {
    match &state.server_status {
        ServerStatus::Error(err) => Some(err.as_str()),
        ServerStatus::Stopped => Some("The server stopped."),
        ServerStatus::Ready(_) if state.feed_error.is_some() => {
            Some("Live updates paused. RushDino is trying to reconnect.")
        }
        _ => None,
    }
}

fn method_choices(
    method: Method,
    busy: bool,
    rush: &RushTheme,
    cx: &mut Context<ServerConnectView>,
) -> impl IntoElement + use<> {
    let view = cx.entity();
    crate::theme::segmented(
        "connect-method",
        &[
            (Method::Local, "This computer"),
            (Method::Remote, "Remote server"),
            (Method::Tailscale, "Tailscale"),
        ],
        method,
        rush,
        move |kind, _, cx| {
            view.update(cx, |this, cx| {
                this.method = Some(kind);
                this.phase = PairPhase::Idle;
                cx.notify();
            })
        },
    )
    .fill(true)
    .disabled(busy)
}

fn render_remote_group(
    view: &mut ServerConnectView,
    rush: &RushTheme,
    snapshot_waiting: Option<(String, String)>,
    cx: &mut Context<ServerConnectView>,
) -> gpui::Div {
    let waiting = snapshot_waiting.is_some() || matches!(view.phase, PairPhase::Waiting { .. });
    // The waiting panel is a status card; the pairing form sits on the page itself, since fields
    // never go inside a list's `item` fill.
    let content = if let Some((url, code)) = snapshot_waiting {
        detail_list([render_waiting_panel(&url, &code, 114, rush)], rush)
    } else {
        match &view.phase {
            PairPhase::Waiting {
                pairing,
                started_at,
                ..
            } => {
                let elapsed = started_at.elapsed().as_secs();
                let remaining = pairing.expires_in_secs.saturating_sub(elapsed);
                detail_list(
                    [render_waiting_panel(
                        &pairing.base_url,
                        &pairing.code,
                        remaining,
                        rush,
                    )],
                    rush,
                )
            }
            _ => {
                let starting = matches!(view.phase, PairPhase::Starting);
                let error_msg = match &view.phase {
                    PairPhase::Error(msg) => Some(msg.clone()),
                    _ => None,
                };
                #[cfg(feature = "visual-snapshot")]
                let error_msg = error_msg.or_else(snapshot::current_error);
                div().w_full().child(render_form_panel(
                    view,
                    starting,
                    error_msg.as_deref(),
                    rush,
                    cx,
                ))
            }
        }
    };

    v_flex()
        .w_full()
        .gap_1p5()
        .when(!waiting && view.tailscale(), |el| {
            let (title, hint) = if view.review_tailnet {
                ("Review server details", "Check the HTTPS address and the device name you’ll see when approving the request.")
            } else if matches!(&view.discovery, Discovery::Found(results) if !results.is_empty()) {
                ("Choose a server", "Select a server to review its address before requesting pairing.")
            } else {
                ("Find your RushDino server", "Connect both devices to the same Tailscale network, then search for your server.")
            };
            el.child(guide_header(title, "remote#tailscale", rush))
                .child(crate::theme::note(hint, rush))
        })
        .when(!waiting && !view.tailscale(), |el| {
            el.child(guide_header("Get a one-time code", "remote", rush))
                .child(crate::theme::note(
                    "Run this on your server, then paste the code below to fill in the address.",
                    rush,
                ))
                .child(view.command("rushdino connect-code", rush, cx))
        })
        .child(content)
}

fn connect_button(id: &'static str, label: &'static str, busy: bool) -> ThemeButton {
    primary_button(id)
        .label(if busy { "Connecting…" } else { label })
        .disabled(busy)
}

fn render_form_panel(
    view: &ServerConnectView,
    starting: bool,
    error: Option<&str>,
    rush: &RushTheme,
    cx: &mut Context<ServerConnectView>,
) -> gpui::AnyElement {
    let with_code = view.has_code(cx);
    let tailscale = view.tailscale();
    if tailscale && !view.review_tailnet {
        return v_flex()
            .w_full()
            .pt_2()
            .gap_3()
            .children(render_discovery(view, rush, cx))
            .child(
                h_flex().child(
                    secondary_button("server-manual")
                        .label("Enter address manually")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.review_tailnet = true;
                            this.tailnet_input
                                .update(cx, |input, cx| input.focus(window, cx));
                            cx.notify();
                        })),
                ),
            )
            .into_any_element();
    }
    let find_btn = tailscale.then(|| {
        ghost_button("server-change")
            .label("Back to search")
            .disabled(starting)
            .on_click(cx.listener(|this, _, _, cx| {
                this.review_tailnet = false;
                this.phase = PairPhase::Idle;
                cx.notify();
            }))
            .into_any_element()
    });

    v_flex()
        .w_full()
        .pt_1()
        .gap_3()
        .when(!tailscale, |el| el.child(field_row(
            "Connect code",
            None,
            field_control(Input::new(&view.code_input)),
            rush,
        )))
        .child(field_row(
            if tailscale { "Tailscale server address" } else { "Server address" },
            find_btn,
            field_control(Input::new(view.address_input())),
            rush,
        ))

        .child(field_row(
            "Device name",
            None,
            field_control(Input::new(&view.device_name_input)),
            rush,
        ))
        .when_some(error, |this, msg| {
            let action = compat_action(&view.app_state, Some(msg), cx);
            this.child(error_block(&view.app_state, msg, action, rush))
        })
        .child(crate::theme::note(if with_code {
            SharedString::from(format!("This computer gets its own key, kept in {SECRET_STORE_LABEL}."))
        } else if tailscale {
            "Request pairing to get a six-character code. Approve it on the server to finish connecting.".into()
        } else {
            "To pair manually, leave the code blank and enter the server address.".into()
        },rush))
        .into_any_element()
}

/// The update button for an error message `check_server_compat` wrote, if it is one.
fn compat_action(
    app_state: &Entity<AppState>,
    msg: Option<&str>,
    cx: &gpui::App,
) -> Option<crate::updates::decide::ButtonSpec> {
    let issue = crate::client::backend::CompatIssue::from_message(msg?)?;
    app_state.read(cx).compat_button(issue)
}

/// The error line; for a message `check_server_compat` wrote it adds the same button the
/// footer's update popover offers (update the app, or copy the server's update command).
fn error_block(
    app_state: &Entity<AppState>,
    msg: &str,
    action: Option<crate::updates::decide::ButtonSpec>,
    rush: &RushTheme,
) -> gpui::AnyElement {
    v_flex()
        .w_full()
        .gap_1p5()
        .child(error_line(msg, rush))
        .when_some(action, |this, mut spec| {
            spec.primary = false;
            this.child(
                h_flex()
                    .pl(px(20.0))
                    .child(crate::shell::updates::action_button(
                        app_state,
                        SharedString::from("server-connect-update"),
                        &spec,
                    )),
            )
        })
        .into_any_element()
}

/// What looking on the tailnet found: each server fills in the address when picked.
fn render_discovery(
    view: &ServerConnectView,
    rush: &RushTheme,
    cx: &mut Context<ServerConnectView>,
) -> Option<gpui::AnyElement> {
    let note = |text: String, color| {
        div()
            .type_size(TYPE_MICRO)
            .text_color(color)
            .child(text)
            .into_any_element()
    };
    match &view.discovery {
        Discovery::Idle => None,
        Discovery::Searching => Some(crate::theme::loading_line("Looking for servers on Tailscale…", rush).into_any_element()),
        Discovery::Error(message) => Some(error_line(message, rush).into_any_element()),
        Discovery::Found(found) if found.is_empty() => Some(note(
            "No server found. Check that RushDino is running and both devices are online in Tailscale. For a custom port, enter the full HTTPS address manually.".to_owned(),
            rush.text_subtle,
        )),
        Discovery::Found(found) => Some(detail_list(found.iter().enumerate().map(|(idx,server)| {
            let url = server.url.clone();
            h_flex().w_full().py_2p5().gap_3().items_center()
                .child(v_flex().flex_1().min_w_0().gap_0p5()
                    .child(div().truncate().type_size(TYPE_SECONDARY).text_color(rush.text).child(server.name.clone()))
                    .child(div().truncate().type_size(TYPE_MICRO).text_color(rush.text_subtle).child(server.url.clone())))
                .child(secondary_button(("server-found",idx)).label("Select")
                    .disabled(matches!(view.phase, PairPhase::Starting))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.tailnet_input.update(cx, |input,cx| input.set_value(url.clone(),window,cx));
                        this.review_tailnet = true;
                        cx.notify();
                    })))
                .into_any_element()
        }),rush).into_any_element()),
    }
}

fn render_waiting_panel(
    base_url: &str,
    code: &str,
    remaining_secs: u64,
    rush: &RushTheme,
) -> gpui::AnyElement {
    let approve_cmd = format!("rushdino pair approve {code}");

    v_flex()
        .w_full()
        .p_4()
        .gap_3()
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(Spinner::new().small().color(rush.accent))
                        .child(
                            div()
                                .type_size(TYPE_SECONDARY)
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(rush.text)
                                .child("Waiting for server approval"),
                        ),
                )
                .child(
                    div()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_subtle)
                        .child(format!("{remaining_secs}s left")),
                ),
        )
        .child(
            v_flex()
                .w_full()
                .py_3()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .font_family(MONO_FONT_FAMILY)
                        .type_size(TYPE_TITLE)
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rush.text)
                        .child(code.to_owned()),
                )
                .child(
                    div()
                        .font_family(MONO_FONT_FAMILY)
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_subtle)
                        .child(base_url.to_owned()),
                ),
        )
        .child(
            v_flex()
                .w_full()
                .gap_1()
                .child(
                    div()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_muted)
                        .child("Run this command in a terminal on the server. Desktop will connect automatically after approval."),
                )
                .child(
                    div()
                        .font_family(MONO_FONT_FAMILY)
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text)
                        .child(approve_cmd),
                )
                .child(
                    div()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_subtle)
                        .child("Or approve it in Settings › Server on a desktop that is already connected."),
                ),
        )
        .into_any_element()
}

/// The saved servers. Connect on a row reaches that server while the one in use keeps running:
/// the row shows it connecting, then the dialog closes; a failure stays on the row with its
/// reason and Try again.
fn render_saved_group(
    app_state: Entity<AppState>,
    profiles: &[ServerProfile],
    state: &AppState,
    recovering: bool,
    busy: bool,
    rush: &RushTheme,
) -> gpui::Div {
    let status = &state.server_status;
    let active_from_env = state.active_server.as_ref().is_some_and(|s| s.from_env);
    let rows = profiles.iter().enumerate().map(|(idx, profile)| {
        let is_active = !active_from_env
            && state.saved_servers.active_profile_id.as_deref() == Some(profile.id.as_str());
        let subtitle = match profile.kind {
            ServerKind::Local => "Local server".to_owned(),
            ServerKind::Remote => profile
                .api_url
                .as_deref()
                .map(|url| {
                    if discovery::is_tailnet_url(url) {
                        format!("Tailscale: {url}")
                    } else {
                        format!("Remote: {url}")
                    }
                })
                .unwrap_or_else(|| "Remote".to_owned()),
        };
        let profile_id_connect = profile.id.clone();
        let profile_id_remove = profile.id.clone();
        let app_connect = app_state.clone();
        let app_remove = app_state.clone();

        let connected = is_active && !recovering && matches!(status, ServerStatus::Ready(_));
        let connecting = state.connecting_to(&profile.id);
        let failed = state
            .connect_error
            .as_ref()
            .filter(|(id, _)| id == &profile.id)
            .map(|(_, reason)| crate::theme::plain_reason(reason));
        let dot = crate::theme::status_dot(
            if connected {
                DotTone::Ok
            } else if connecting {
                DotTone::Live
            } else if (is_active && recovering) || failed.is_some() {
                DotTone::Bad
            } else {
                DotTone::Idle
            },
            rush,
        );

        let mut row = h_flex()
            .w_full()
            .min_h(px(52.0))
            .py_2p5()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap_2p5()
                    .child(dot)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(
                                div()
                                    .type_size(TYPE_SECONDARY)
                                    .text_color(rush.text)
                                    .truncate()
                                    .child(profile.name.clone()),
                            )
                            .child(
                                div()
                                    .type_size(TYPE_MICRO)
                                    .text_color(rush.text_subtle)
                                    .truncate()
                                    .child(subtitle),
                            )
                            .when_some(failed.clone(), |column, reason| {
                                column.child(div().pt_1().child(error_line(&reason, rush)))
                            }),
                    ),
            );

        let mut actions = h_flex().flex_shrink_0().items_center().gap_2();
        if is_active && !matches!(status, ServerStatus::Unconfigured) {
            actions = actions.child(
                div()
                    .type_size(TYPE_MICRO)
                    .text_color(if connected {
                        rush.success
                    } else {
                        rush.text_subtle
                    })
                    .child(if connected {
                        "Connected"
                    } else if recovering {
                        "Interrupted"
                    } else {
                        "Connecting…"
                    }),
            );
        } else {
            actions = actions.child(
                secondary_button(("server-connect", idx))
                    .label(if connecting {
                        "Connecting…"
                    } else if failed.is_some() {
                        crate::theme::TRY_AGAIN
                    } else {
                        "Connect"
                    })
                    .loading(connecting)
                    .disabled(busy)
                    .on_click(move |_, _, cx| {
                        app_connect.update(cx, |s, cx| {
                            s.connect_saved_server(profile_id_connect.clone(), cx);
                        });
                    }),
            );
        }
        actions = actions.child(
            crate::theme::action_icon(("server-remove", idx), KitIcon::Trash, "Remove server")
                .disabled(busy)
                .on_click(move |_, _, cx| {
                    app_remove.update(cx, |s, cx| {
                        s.remove_server_profile(&profile_id_remove, cx);
                    });
                }),
        );
        row = row.child(actions);
        row.into_any_element()
    });

    v_flex()
        .w_full()
        .gap_1p5()
        .child(
            div()
                .px(px(2.0))
                .child(detail_heading("Saved servers", rush)),
        )
        .child(detail_list(rows, rush))
}

fn render_local_group(
    #[cfg(target_os = "macos")] folder: Option<&std::path::Path>,
    rush: &RushTheme,
) -> gpui::Div {
    #[cfg(target_os = "macos")]
    let subtitle = folder
        .map(|path| format!("Data folder: {}", path.display()))
        .unwrap_or_else(|| "Running on this computer".to_owned());
    #[cfg(not(target_os = "macos"))]
    let subtitle = "Run a managed server on this computer.";

    let row = h_flex()
        .w_full()
        .min_h(px(52.0))
        .py_2p5()
        .items_center()
        .justify_between()
        .gap_4()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(
                    div()
                        .type_size(TYPE_SECONDARY)
                        .text_color(rush.text)
                        .child("Local server"),
                )
                .child(
                    div()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_subtle)
                        .child(subtitle),
                ),
        )
        .into_any_element();

    detail_list([row], rush)
}

fn guide_header(title: &'static str, page: &'static str, rush: &RushTheme) -> gpui::Div {
    h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .child(
            crate::theme::section_heading(div())
                .text_color(rush.text)
                .child(title),
        )
        .child(
            ghost_button("server-guide")
                .label("Setup guide")
                .on_click(move |_, _, cx| {
                    cx.open_url(&format!("https://docs.rushdino.app/install/{page}"));
                }),
        )
}

impl ServerConnectView {
    fn command(
        &self,
        command: &'static str,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let copied = self.copied_command == Some(command);
        let copy = crate::theme::action_icon(
            command,
            if copied {
                KitIcon::Check
            } else {
                KitIcon::Copy
            },
            if copied { "Copied" } else { "Copy command" },
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(command.to_owned()));
            this.copied_command = Some(command);
            cx.notify();
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(NOTE_HIDE_AFTER).await;
                let _ = this.update(cx, |this, cx| {
                    if this.copied_command == Some(command) {
                        this.copied_command = None;
                        cx.notify();
                    }
                });
            })
            .detach();
        }));
        crate::theme::command_field(command, copy, rush)
    }
}

fn field_row(
    label: &'static str,
    trailing: Option<gpui::AnyElement>,
    input: impl IntoElement,
    rush: &RushTheme,
) -> gpui::Div {
    v_flex()
        .w_full()
        .gap_1p5()
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .child(crate::theme::form_label(label, rush))
                .children(trailing),
        )
        .child(input)
}
