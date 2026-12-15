use std::time::{Duration, Instant};

use gpui::{
    AppContext as _, ClipboardItem, Context, Entity, FocusHandle, Focusable as _,
    InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Render, ScrollHandle,
    SharedString, StatefulInteractiveElement, Styled, Subscription, Task, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable, Sizable as _, h_flex,
    input::{Input, InputEvent, InputState},
    scroll::ScrollableElement as _,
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
    ActiveRushTheme, NOTE_HIDE_AFTER, RADIUS_PILL, RushTheme, TYPE_MICRO, TYPE_SECONDARY,
    TYPE_TITLE, field_control, ghost_button, grouped_list, primary_button, secondary_button,
    section_label,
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
    focus_handle: FocusHandle,
    page_scroll: ScrollHandle,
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
    poll_task: Option<Task<()>>,
    code_attempt: Option<(String, Option<String>, ed25519_dalek::SigningKey)>,
    _subscriptions: Vec<Subscription>,
}

impl ServerConnectView {
    pub fn new(app_state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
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
            app_state,
            focus_handle: cx.focus_handle(),
            page_scroll: ScrollHandle::new(),
            code_input,
            url_input,
            tailnet_input,
            device_name_input,
            method: None,
            copied_command: None,
            phase: PairPhase::Idle,
            discovery: Discovery::Idle,
            clear_code: false,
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
        if matches!(self.phase, PairPhase::Starting | PairPhase::Waiting { .. }) {
            return;
        }
        #[cfg(target_os = "macos")]
        self.app_state
            .update(cx, |state, _| state.cancel_local_attempt());
        if self.tailscale() && self.tailnet_input.read(cx).value().trim().is_empty() {
            self.find_servers(cx);
            return;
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

    fn save_server(
        &self,
        connected: ConnectedServer,
        base_url: String,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.app_state.update(cx, |state, cx| {
            state.complete_remote_pairing(
                connected.server_name,
                base_url,
                &connected.credential,
                connected.cert_sha256,
                cx,
            )
        })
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
            let Ok(result) = rx.await else {
                return;
            };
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

impl Render for ServerConnectView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.clear_code) {
            self.code_input
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        let rush = *cx.rush_theme();
        let state = self.app_state.read(cx);
        let can_close = !matches!(state.server_status, ServerStatus::Unconfigured);
        let padding = crate::theme::page_content_padding(window);
        let saved_profiles: Vec<_> = state
            .saved_servers
            .profiles
            .iter()
            .filter(|p| !cfg!(target_os = "macos") || p.kind != ServerKind::Local)
            .cloned()
            .collect();
        let recovery = match &state.server_status {
            ServerStatus::Error(err) => Some(err.as_str()),
            ServerStatus::Stopped => Some("The server stopped."),
            ServerStatus::Ready(_) if state.feed_error.is_some() => {
                Some("Live updates paused. RushDino is trying to reconnect.")
            }
            _ => None,
        };
        let recovering = recovery.is_some();
        let tailnet_recovery = recovering
            && state
                .active_server
                .as_ref()
                .map(|s| s.api_url.as_deref())
                .unwrap_or_else(|| {
                    state
                        .saved_servers
                        .active_profile()
                        .and_then(|p| p.api_url.as_deref())
                })
                .is_some_and(discovery::is_tailnet_url);
        if tailnet_recovery && self.method.is_none() {
            self.method = Some(Method::Tailscale);
        }
        let recovery_panel = recovery.map(|reason| {
            let app = self.app_state.clone();
            let name = state
                .active_server
                .as_ref()
                .map(|server| server.name.as_str())
                .or_else(|| {
                    state
                        .saved_servers
                        .active_profile()
                        .map(|p| p.name.as_str())
                })
                .unwrap_or("Server");
            h_flex()
                .w_full()
                .items_center()
                .gap_3()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(
                            crate::theme::section_heading(div())
                                .truncate()
                                .text_color(rush.text)
                                .child(name.to_owned()),
                        )
                        .child(error_block(
                            &app,
                            &crate::theme::plain_reason(reason),
                            compat_action(&app, Some(reason), cx),
                            &rush,
                        )),
                )
                .child(
                    h_flex().child(
                        secondary_button("connect-retry")
                            .label("Reconnect")
                            .on_click(move |_, _, cx| {
                                app.update(cx, |s, cx| {
                                    s.close_server_connect(cx);
                                    s.retry_connect(cx);
                                });
                            }),
                    ),
                )
        });
        #[cfg(target_os = "macos")]
        let local_available = state.local_discovered.is_some();
        #[cfg(target_os = "macos")]
        let local_busy = state.local_connecting;
        #[cfg(not(target_os = "macos"))]
        let local_available = state.local_binary_available;
        #[cfg(not(target_os = "macos"))]
        let local_busy = false;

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
        let busy =
            local_busy || matches!(self.phase, PairPhase::Starting | PairPhase::Waiting { .. });
        #[cfg(target_os = "macos")]
        let local_folder = state.local_data_folder.clone();

        #[cfg(feature = "visual-snapshot")]
        let snapshot_waiting = snapshot::current_waiting();
        #[cfg(not(feature = "visual-snapshot"))]
        let snapshot_waiting: Option<(String, String)> = None;

        let saved_group = (!saved_profiles.is_empty()).then(|| {
            render_saved_group(
                self.app_state.clone(),
                &saved_profiles,
                state,
                recovering,
                &rush,
            )
        });
        let choices = method_choices(method, busy, &rush, cx);
        let panel = match method {
            Method::Remote | Method::Tailscale => {
                render_remote_group(self, &rush, snapshot_waiting, cx)
            }
            Method::Local if local_available => render_local_group(
                self.app_state.clone(),
                local_busy,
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

        let app_for_esc = self.app_state.clone();
        let app_for_close = self.app_state.clone();
        let app_for_settings = self.app_state.clone();

        let header = v_flex()
                            .w_full()
                            .gap_1p5()
                            .child(
                                crate::shell::window_drag(h_flex().id("server-connect-title"))
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap_2p5()
                                            .child(
                                                gpui::img(crate::assets::APP_ICON)
                                                    .size(px(28.0))
                                                    .rounded(crate::theme::RADIUS_SM)
                                                    .flex_shrink_0(),
                                            )
                                            .child(
                                                crate::theme::page_title(div())
                                                    .text_color(rush.text)
                                                    .child(if recovering {
                                                        "Reconnect to RushDino"
                                                    } else {
                                                        "Connect to RushDino"
                                                    }),
                                            ),
                                    )
                                    .when(can_close, |this| {
                                        this.child(
                                            ghost_button("server-connect-close")
                                                .label("Close")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.cancel_pair(cx);
                                                    app_for_close
                                                        .update(cx, |s, cx| s.close_server_connect(cx));
                                                })),
                                        )
                                    })
                                    .when(!can_close, |this| {
                                        this.child(ghost_button("server-connect-settings")
                                            .label("Open settings")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.cancel_pair(cx);
                                                app_for_settings.update(cx, |s, cx| {
                                                    s.show_server_connect = false;
                                                    s.navigate(crate::state::NavSection::Settings, cx);
                                                    cx.notify();
                                                });
                                            })))
                                    }),
                            )
                            .child(
                                div()
                                    .type_size(TYPE_SECONDARY)
                                    .text_color(rush.text_subtle)
                                    .child(
                                        if tailnet_recovery {
                                            "Check that both devices are online in Tailscale, then reconnect. You only need to pair again if this device lost access."
                                        } else if recovering {
                                            "Check that the server is running and your network is available, then reconnect or choose another server."
                                        } else {
                                            "Your server runs your bots and stores your chats. Choose where it runs."
                                        },
                                    ),
                            );
        let form = v_flex()
            .id("server-connect-scroll")
            .w_full()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.page_scroll)
            .vertical_scrollbar(&self.page_scroll)
            .child(
                v_flex()
                    .w_full()
                    .flex_none()
                    .px_6()
                    .pb_6()
                    .gap_5()
                    .children(recovery_panel)
                    .children(error)
                    .children(saved_group)
                    .child(choices)
                    .child(panel),
            );

        // Keep the title and navigation in reach while long server lists scroll.
        let card = crate::theme::floating_surface(v_flex(), &rush)
            .w_full()
            .max_w(crate::theme::DIALOG_WIDTH_LG)
            .max_h_full()
            .min_h_0()
            .border_1()
            .border_color(rush.hair)
            .child(div().w_full().flex_none().p_6().child(header))
            .child(form);
        v_flex()
            .id("server-connect")
            .track_focus(&self.focus_handle)
            .size_full()
            .relative()
            .items_center()
            .justify_center()
            .bg(rush.sunken)
            .px(padding)
            .py(padding.max(px(36.0)))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" && can_close {
                    this.cancel_pair(cx);
                    app_for_esc.update(cx, |s, cx| s.close_server_connect(cx));
                }
            }))
            .child(
                crate::shell::window_drag(div().id("server-connect-top"))
                    .absolute()
                    .inset_0(),
            )
            .child(card)
    }
}

fn method_choices(
    method: Method,
    busy: bool,
    rush: &RushTheme,
    cx: &mut Context<ServerConnectView>,
) -> gpui::Div {
    crate::theme::choice_grid(
        3,
        [
            (Method::Local, KitIcon::Laptop, "This computer"),
            (Method::Remote, KitIcon::Server, "Remote server"),
            (Method::Tailscale, KitIcon::Network, "Tailscale"),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (kind, icon, label))| {
            let selected = method == kind;
            let color = if selected {
                rush.accent_text
            } else {
                rush.text
            };
            h_flex()
                .id(("connect-method", i))
                .w_full()
                .items_center()
                .justify_center()
                .gap_2()
                .py_3()
                .rounded(crate::theme::RADIUS_MD)
                .border_1()
                .border_color(if selected { rush.accent } else { rush.hair })
                .bg(if selected {
                    rush.accent_surface
                } else {
                    rush.item
                })
                .text_color(color)
                .type_size(TYPE_SECONDARY)
                .child(
                    gpui_component::Icon::new(icon)
                        .size(crate::theme::ICON_LG)
                        .text_color(color),
                )
                .child(label)
                .when(!busy && !selected, |el| {
                    el.cursor_pointer()
                        .hover(|el| el.bg(rush.tonal_hover))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.method = Some(kind);
                            this.phase = PairPhase::Idle;
                            this.focus_handle.focus(window, cx);
                            cx.notify();
                        }))
                })
                .into_any_element()
        }),
    )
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
        grouped_list(
            [render_waiting_panel(
                view, &url, &code, 114, false, rush, cx,
            )],
            rush,
        )
    } else {
        match &view.phase {
            PairPhase::Waiting {
                pairing,
                started_at,
                copied,
            } => {
                let elapsed = started_at.elapsed().as_secs();
                let remaining = pairing.expires_in_secs.saturating_sub(elapsed);
                grouped_list(
                    [render_waiting_panel(
                        view,
                        &pairing.base_url,
                        &pairing.code,
                        remaining,
                        *copied,
                        rush,
                        cx,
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
            el.child(guide_header("Find your RushDino server", "remote#tailscale", rush))
                .child(crate::theme::note(
                    match &view.discovery {
                        Discovery::Found(servers) if !servers.is_empty() => "Select your server from the results below. Check its address before requesting pairing.",
                        _ if !view.tailnet_input.read(cx).value().trim().is_empty() => "Check the server address and the name this computer will show for approval.",
                        _ => "Connect both devices to the same Tailscale network. Search for a server or enter its HTTPS address.",
                    },
                    rush,
                ))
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

fn connect_button(
    id: &'static str,
    label: &'static str,
    busy: bool,
) -> gpui_component::button::Button {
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
    let missing_address = tailscale && view.tailnet_input.read(cx).value().trim().is_empty();
    let pair_btn = connect_button(
        "server-pair-start",
        if with_code {
            "Connect"
        } else if tailscale {
            "Request pairing"
        } else {
            "Pair server"
        },
        starting,
    )
    .on_click(cx.listener(|this, _, _, cx| this.start_pair(cx)));

    let searching = matches!(view.discovery, Discovery::Searching);
    let find_btn = tailscale.then(|| {
        secondary_button("server-find")
            .label(match view.discovery {
                Discovery::Idle => "Find servers",
                Discovery::Searching => "Searching…",
                _ => "Search again",
            })
            .disabled(starting || searching)
            .on_click(cx.listener(|this, _, _, cx| this.find_servers(cx)))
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
        .when(tailscale, |el| el.children(render_discovery(view, rush, cx)))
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
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap_3()
                .pt_1()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_subtle)
                        .child(if with_code {
                            SharedString::from(format!(
                                "This computer gets its own key, kept in {SECRET_STORE_LABEL}."
                            ))
                        } else if tailscale {
                            "Request pairing to get a six-character code. Approve it on the server to finish connecting.".into()
                        } else {
                            "To pair manually, leave the code blank and enter the server address.".into()
                        }),
                )
                .child(pair_btn.disabled(starting || missing_address)),
        )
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
        .when_some(action, |this, spec| {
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
        Discovery::Idle | Discovery::Searching => None,
        Discovery::Error(message) => Some(error_line(message, rush).into_any_element()),
        Discovery::Found(found) if found.is_empty() => Some(note(
            "No server found. Check that RushDino is running and both devices are online in Tailscale. For a custom port, enter the full HTTPS address above.".to_owned(),
            rush.text_subtle,
        )),
        Discovery::Found(found) => Some(grouped_list(found.iter().enumerate().map(|(idx,server)| {
            let url = server.url.clone();
            h_flex().w_full().px_4().py_2p5().gap_3().items_center()
                .child(v_flex().flex_1().min_w_0().gap_0p5()
                    .child(div().truncate().type_size(TYPE_SECONDARY).text_color(rush.text).child(server.name.clone()))
                    .child(div().truncate().type_size(TYPE_MICRO).text_color(rush.text_subtle).child(server.url.clone())))
                .child(secondary_button(("server-found",idx)).label("Select")
                    .disabled(matches!(view.phase, PairPhase::Starting))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.tailnet_input.update(cx, |input,cx| input.set_value(url.clone(),window,cx));
                        this.discovery = Discovery::Idle;
                        cx.notify();
                    })))
                .into_any_element()
        }),rush).into_any_element()),
    }
}

fn render_waiting_panel(
    _view: &ServerConnectView,
    base_url: &str,
    code: &str,
    remaining_secs: u64,
    copied: bool,
    rush: &RushTheme,
    cx: &mut Context<ServerConnectView>,
) -> gpui::AnyElement {
    let code_owned = code.to_owned();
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
                .border_t_1()
                .border_b_1()
                .border_color(rush.hair)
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
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_end()
                .gap_2()
                .child(
                    ghost_button("server-pair-cancel")
                        .label("Cancel")
                        .on_click(cx.listener(|this, _, _, cx| this.cancel_pair(cx))),
                )
                .child(
                    secondary_button("server-pair-copy")
                        .label(if copied { "Copied" } else { "Copy command" })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.copy_approve_command(&code_owned, cx);
                        })),
                ),
        )
        .into_any_element()
}

fn render_saved_group(
    app_state: Entity<AppState>,
    profiles: &[ServerProfile],
    state: &AppState,
    recovering: bool,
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
                        format!("Tailscale · {url}")
                    } else {
                        format!("Remote · {url}")
                    }
                })
                .unwrap_or_else(|| "Remote".to_owned()),
        };
        let profile_id_connect = profile.id.clone();
        let profile_id_remove = profile.id.clone();
        let app_connect = app_state.clone();
        let app_remove = app_state.clone();

        let connected = is_active && !recovering && matches!(status, ServerStatus::Ready(_));
        let dot = if connected {
            div()
                .size(px(7.0))
                .rounded(RADIUS_PILL)
                .bg(rush.success_fill)
        } else {
            div()
                .size(px(7.0))
                .rounded(RADIUS_PILL)
                .border_1()
                .border_color(rush.text_subtle)
        };

        let mut row = h_flex()
            .w_full()
            .min_h(px(52.0))
            .px_4()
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
                            ),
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
                    .label("Connect")
                    .on_click(move |_, _, cx| {
                        app_connect.update(cx, |s, cx| {
                            s.select_server_profile(profile_id_connect.clone(), cx);
                        });
                    }),
            );
        }
        actions = actions.child(
            crate::theme::action_icon(("server-remove", idx), KitIcon::Trash, "Remove server")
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
                .child(section_label("Saved servers", rush)),
        )
        .child(grouped_list(rows, rush))
}

fn render_local_group(
    app_state: Entity<AppState>,
    local_busy: bool,
    #[cfg(target_os = "macos")] folder: Option<&std::path::Path>,
    rush: &RushTheme,
) -> gpui::Div {
    #[cfg(target_os = "macos")]
    let subtitle = folder
        .map(|path| format!("Data folder · {}", path.display()))
        .unwrap_or_else(|| "Running on this computer".to_owned());
    #[cfg(not(target_os = "macos"))]
    let subtitle = "Run a managed server on this computer.";

    let row = h_flex()
        .w_full()
        .min_h(px(52.0))
        .px_4()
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
        .child(
            connect_button("server-use-local", "Use local server", local_busy).on_click({
                let app_state = app_state.clone();
                move |_, _, cx| {
                    app_state.update(cx, |s, cx| s.use_local_server(cx));
                }
            }),
        )
        .into_any_element();

    grouped_list([row], rush)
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
