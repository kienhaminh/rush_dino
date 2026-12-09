use std::time::{Duration, Instant};

use gpui::{
    AppContext as _, ClipboardItem, Context, Entity, FocusHandle, Focusable as _,
    InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Render, ScrollHandle,
    StatefulInteractiveElement, Styled, Subscription, Task, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable, Icon, IconName, Sizable as _, h_flex,
    input::{Input, InputEvent, InputState},
    scroll::ScrollableElement as _,
    spinner::Spinner,
    v_flex,
};

use gpui_kit_assets::IconName as KitIcon;

use crate::client::pairing::{self, ActivePairing, PairingPollResult};
use crate::client::profiles::{ServerKind, ServerProfile, normalize_server_url};
use crate::fonts::MONO_FONT_FAMILY;
use crate::state::{AppState, ServerStatus};
use crate::theme::{
    ActiveRushTheme, RADIUS_PILL, RushTheme, TYPE_MICRO, TYPE_SECONDARY, TYPE_TITLE, field_control,
    ghost_button, grouped_list, primary_button, secondary_button, section_label,
};

const PAIR_POLL_INTERVAL: Duration = Duration::from_secs(2);

#[cfg(feature = "visual-snapshot")]
pub mod snapshot {
    use std::cell::RefCell;

    thread_local! {
        static WAITING_CODE: RefCell<Option<(String, String)>> = const { RefCell::new(None) };
    }

    pub fn set_waiting(fixture: Option<(String, String)>) {
        WAITING_CODE.with(|f| *f.borrow_mut() = fixture);
    }

    pub(super) fn current_waiting() -> Option<(String, String)> {
        WAITING_CODE.with(|f| f.borrow().clone())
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

pub struct ServerConnectView {
    app_state: Entity<AppState>,
    focus_handle: FocusHandle,
    page_scroll: ScrollHandle,
    url_input: Entity<InputState>,
    device_name_input: Entity<InputState>,
    phase: PairPhase,
    poll_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl ServerConnectView {
    pub fn new(app_state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let url_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("rushdino.tailnet.ts.net"));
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

        let url_sub = cx.subscribe(&url_input, |this, _, event: &InputEvent, cx| match event {
            InputEvent::PressEnter { .. } => this.start_pair(cx),
            InputEvent::Change if matches!(this.phase, PairPhase::Error(_)) => {
                this.phase = PairPhase::Idle;
                cx.notify();
            }
            _ => {}
        });
        let device_sub =
            cx.subscribe(
                &device_name_input,
                |this, _, event: &InputEvent, cx| match event {
                    InputEvent::PressEnter { .. } => this.start_pair(cx),
                    InputEvent::Change if matches!(this.phase, PairPhase::Error(_)) => {
                        this.phase = PairPhase::Idle;
                        cx.notify();
                    }
                    _ => {}
                },
            );
        let state_sub = cx.observe(&app_state, |this, state, cx| {
            let s = state.read(cx);
            let showing =
                s.show_server_connect || matches!(s.server_status, ServerStatus::Unconfigured);
            if !s.show_server_connect {
                this.poll_task = None;
                if matches!(this.phase, PairPhase::Waiting { .. } | PairPhase::Starting) {
                    this.phase = PairPhase::Idle;
                }
            }
            if showing {
                cx.notify();
            }
        });

        Self {
            app_state,
            focus_handle: cx.focus_handle(),
            page_scroll: ScrollHandle::new(),
            url_input,
            device_name_input,
            phase: PairPhase::Idle,
            poll_task: None,
            _subscriptions: vec![url_sub, device_sub, state_sub],
        }
    }

    fn start_pair(&mut self, cx: &mut Context<Self>) {
        if matches!(self.phase, PairPhase::Starting | PairPhase::Waiting { .. }) {
            return;
        }
        let raw_url = self.url_input.read(cx).value().to_string();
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
                        Ok(PairingPollResult::Approved {
                            api_secret,
                            server_name,
                            ..
                        }) => {
                            done = true;
                            view.poll_task = None;
                            let saved = view.app_state.update(cx, |state, cx| {
                                state.complete_remote_pairing(
                                    server_name,
                                    active.base_url.clone(),
                                    api_secret,
                                    cx,
                                )
                            });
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
        cx.notify();
    }
}

impl Render for ServerConnectView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let state = self.app_state.read(cx);
        let can_close = !matches!(state.server_status, ServerStatus::Unconfigured);
        let saved_profiles = state.saved_servers.profiles.clone();
        let active_id = state.saved_servers.active_profile_id.clone();
        let local_available = state.local_binary_available;
        let active_from_env = state.active_server.as_ref().is_some_and(|s| s.from_env);

        #[cfg(feature = "visual-snapshot")]
        let snapshot_waiting = snapshot::current_waiting();
        #[cfg(not(feature = "visual-snapshot"))]
        let snapshot_waiting: Option<(String, String)> = None;

        let remote_group = render_remote_group(self, &rush, snapshot_waiting, cx);
        let saved_group = (!saved_profiles.is_empty()).then(|| {
            render_saved_group(
                self.app_state.clone(),
                &saved_profiles,
                active_id.as_deref(),
                active_from_env,
                &rush,
            )
        });
        let local_group = render_local_group(self.app_state.clone(), local_available, &rush);

        let app_for_esc = self.app_state.clone();
        let app_for_close = self.app_state.clone();

        div()
            .id("server-connect-scroll")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(rush.canvas)
            .overflow_y_scroll()
            .track_scroll(&self.page_scroll)
            .vertical_scrollbar(&self.page_scroll)
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" && can_close {
                    this.cancel_pair(cx);
                    app_for_esc.update(cx, |s, cx| s.close_server_connect(cx));
                }
            }))
            // The page's blank top drags the window (the first-run screen has no rail); it
            // scrolls away with the page.
            .child(crate::shell::window_drag(div().id("server-connect-top")).w_full().h(px(32.0)))
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(540.0))
                    .mx_auto()
                    .px_6()
                    .pb_8()
                    .gap_6()
                    .child(
                        v_flex()
                            .w_full()
                            .gap_1p5()
                            .child(
                                crate::shell::window_drag(h_flex().id("server-connect-title"))
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(TYPE_TITLE)
                                            .line_height(px(26.0))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(rush.text)
                                            .child("Connect to RushDino"),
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
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(TYPE_SECONDARY)
                                    .line_height(px(18.0))
                                    .text_color(rush.text_subtle)
                                    .child(
                                        "Pair with your private server over Tailscale, or run RushDino locally on this computer.",
                                    ),
                            ),
                    )
                    .child(remote_group)
                    .children(saved_group)
                    .child(local_group),
            )
    }
}

fn render_remote_group(
    view: &mut ServerConnectView,
    rush: &RushTheme,
    snapshot_waiting: Option<(String, String)>,
    cx: &mut Context<ServerConnectView>,
) -> gpui::Div {
    let content = if let Some((url, code)) = snapshot_waiting {
        vec![render_waiting_panel(
            view, &url, &code, 114, false, rush, cx,
        )]
    } else {
        match &view.phase {
            PairPhase::Waiting {
                pairing,
                started_at,
                copied,
            } => {
                let elapsed = started_at.elapsed().as_secs();
                let remaining = pairing.expires_in_secs.saturating_sub(elapsed);
                vec![render_waiting_panel(
                    view,
                    &pairing.base_url,
                    &pairing.code,
                    remaining,
                    *copied,
                    rush,
                    cx,
                )]
            }
            _ => {
                let starting = matches!(view.phase, PairPhase::Starting);
                let error_msg = match &view.phase {
                    PairPhase::Error(msg) => Some(msg.clone()),
                    _ => None,
                };
                vec![render_form_panel(
                    view,
                    starting,
                    error_msg.as_deref(),
                    rush,
                    cx,
                )]
            }
        }
    };

    v_flex()
        .w_full()
        .gap_1p5()
        .child(
            div()
                .px(px(2.0))
                .child(section_label("Remote server", rush)),
        )
        .child(grouped_list(content, rush))
}

fn render_form_panel(
    view: &ServerConnectView,
    starting: bool,
    error: Option<&str>,
    rush: &RushTheme,
    cx: &mut Context<ServerConnectView>,
) -> gpui::AnyElement {
    let pair_btn = primary_button("server-pair-start")
        .label(if starting {
            "Connecting…"
        } else {
            "Pair server"
        })
        .disabled(starting)
        .on_click(cx.listener(|this, _, _, cx| this.start_pair(cx)));

    v_flex()
        .w_full()
        .p_4()
        .gap_3()
        .child(field_row(
            "Server address",
            field_control(Input::new(&view.url_input)),
            rush,
        ))
        .child(field_row(
            "Device name",
            field_control(Input::new(&view.device_name_input)),
            rush,
        ))
        .when_some(error, |this, msg| {
            this.child(
                h_flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        Icon::new(IconName::CircleAlert)
                            .small()
                            .text_color(rush.danger),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(TYPE_MICRO)
                            .text_color(rush.danger)
                            .child(msg.to_owned()),
                    ),
            )
        })
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .pt_1()
                .child(
                    div()
                        .text_size(TYPE_MICRO)
                        .text_color(rush.text_subtle)
                        .child("Credentials are saved in your OS keychain."),
                )
                .child(pair_btn),
        )
        .into_any_element()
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
                                .text_size(TYPE_SECONDARY)
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(rush.text)
                                .child("Approve this device on the server"),
                        ),
                )
                .child(
                    div()
                        .text_size(TYPE_MICRO)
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
                        .text_size(TYPE_TITLE)
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rush.text)
                        .child(code.to_owned()),
                )
                .child(
                    div()
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(TYPE_MICRO)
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
                        .text_size(TYPE_MICRO)
                        .text_color(rush.text_muted)
                        .child("Run on your server:"),
                )
                .child(
                    div()
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(TYPE_MICRO)
                        .text_color(rush.text)
                        .child(approve_cmd),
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
    active_id: Option<&str>,
    active_from_env: bool,
    rush: &RushTheme,
) -> gpui::Div {
    let rows = profiles.iter().enumerate().map(|(idx, profile)| {
        let is_active = !active_from_env && active_id == Some(profile.id.as_str());
        let subtitle = match profile.kind {
            ServerKind::Local => "Local server".to_owned(),
            ServerKind::Remote => profile
                .api_url
                .as_deref()
                .map(|url| format!("Tailscale · {url}"))
                .unwrap_or_else(|| "Remote · Tailscale".to_owned()),
        };
        let profile_id_connect = profile.id.clone();
        let profile_id_remove = profile.id.clone();
        let app_connect = app_state.clone();
        let app_remove = app_state.clone();

        let dot = if is_active {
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
                                    .text_size(TYPE_SECONDARY)
                                    .text_color(rush.text)
                                    .truncate()
                                    .child(profile.name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(TYPE_MICRO)
                                    .text_color(rush.text_subtle)
                                    .truncate()
                                    .child(subtitle),
                            ),
                    ),
            );

        let mut actions = h_flex().flex_shrink_0().items_center().gap_2();
        if is_active {
            actions = actions.child(
                div()
                    .text_size(TYPE_MICRO)
                    .text_color(rush.success)
                    .child("Connected"),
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
    local_available: bool,
    rush: &RushTheme,
) -> gpui::Div {
    let subtitle = if local_available {
        "Run a managed RushDino server directly on this computer."
    } else {
        "Install the rushdino CLI on PATH to run a local server."
    };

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
                        .text_size(TYPE_SECONDARY)
                        .text_color(rush.text)
                        .child("Local server"),
                )
                .child(
                    div()
                        .text_size(TYPE_MICRO)
                        .text_color(rush.text_subtle)
                        .child(subtitle),
                ),
        )
        .child(
            secondary_button("server-use-local")
                .label("Use local server")
                .disabled(!local_available)
                .on_click(move |_, _, cx| {
                    app_state.update(cx, |s, cx| s.use_local_server(cx));
                }),
        )
        .into_any_element();

    v_flex()
        .w_full()
        .gap_1p5()
        .child(
            div()
                .px(px(2.0))
                .child(section_label("This computer", rush)),
        )
        .child(grouped_list([row], rush))
}

fn field_row(label: &'static str, input: impl IntoElement, rush: &RushTheme) -> gpui::Div {
    v_flex()
        .w_full()
        .gap_1()
        .child(
            div()
                .text_size(TYPE_MICRO)
                .text_color(rush.text_muted)
                .child(label),
        )
        .child(input)
}
