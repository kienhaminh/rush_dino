use gpui::{
    AppContext as _, ClipboardItem, Context, Entity, InteractiveElement, IntoElement,
    ParentElement, SharedString, Styled, Subscription, Window, div, prelude::FluentBuilder as _,
    px,
};
use gpui_component::{Disableable, WindowExt as _, dialog::Dialog, h_flex, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use crate::client::profiles::{ServerKind, ServerProfile};
use crate::state::{AppState, ServerStatus};
use crate::theme::TypeScale as _;
use crate::theme::error_line;
use crate::theme::{
    ActiveRushTheme, DialogWidth, DotTone, NOTE_HIDE_AFTER, RushTheme, TYPE_MICRO, TYPE_SECONDARY,
    ThemeButton, detail_heading, detail_list, dialog_footer, dialog_frame, dialog_title,
    ghost_button, primary_button, secondary_button,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Method {
    Local,
    Remote,
}

pub struct ServerConnectView {
    app_state: Entity<AppState>,
    show_recovery: bool,
    method: Option<Method>,
    copied_command: Option<&'static str>,
    _subscriptions: Vec<Subscription>,
}

impl ServerConnectView {
    pub(crate) fn open(
        app_state: Entity<AppState>,
        window: &mut Window,
        cx: &mut gpui::App,
    ) -> Entity<Self> {
        let view = cx.new(|cx| Self::new(app_state, cx));
        let form = view.clone();
        window.open_dialog(cx, move |dialog, window, cx| {
            form.update(cx, |this, cx| this.dialog(dialog, window, cx))
        });
        view
    }

    fn new(app_state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        let state_sub = cx.observe(&app_state, |this, state, cx| {
            let s = state.read(cx);
            let showing = s.connection_chooser_visible();
            if !showing {
                this.method = None;
            }
            if showing {
                cx.notify();
            }
        });
        let show_recovery = {
            let state = app_state.read(cx);
            interrupted(state).is_some() || state.reconnecting()
        };
        Self {
            show_recovery,
            app_state,
            method: None,
            copied_command: None,
            _subscriptions: vec![state_sub],
        }
    }

    fn dialog(&mut self, dialog: Dialog, _window: &mut Window, cx: &mut Context<Self>) -> Dialog {
        let rush = *cx.rush_theme();
        let state = self.app_state.read(cx);
        let can_close = !matches!(state.server_status, ServerStatus::Unconfigured);
        let saved_profiles: Vec<_> = state
            .saved_servers
            .profiles
            .iter()
            .filter(|p| {
                (crate::state::REMOTE_SERVERS_ENABLED || p.kind == ServerKind::Local)
                    && (!cfg!(target_os = "macos") || p.kind != ServerKind::Local)
            })
            .cloned()
            .collect();
        let reconnecting = state.reconnecting();
        let connecting = state.pending_connect.is_some();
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
        let method = self.method.unwrap_or(Method::Local);
        let busy = local_busy || connecting;
        #[cfg(target_os = "macos")]
        let local_folder = state.local_data_folder.clone();

        let saved_group = (!show_recovery && !saved_profiles.is_empty()).then(|| {
            render_saved_group(
                self.app_state.clone(),
                &saved_profiles,
                state,
                recovering,
                busy,
                &rush,
            )
        });
        let title = crate::shell::window_drag(h_flex().id("server-connect-title"))
            .gap_2()
            .items_center()
            .mr_6()
            .child(
                gpui::img(crate::theme::assets::APP_ICON)
                    .size(px(24.0))
                    .rounded(crate::theme::RADIUS_SM),
            )
            .child(dialog_title(if show_recovery {
                "Reconnect to RushDino"
            } else {
                "Connect to RushDino"
            }));
        let can_dismiss = can_close && !local_busy;
        let cancel = self.app_state.clone();
        let frame = dialog_frame(crate::theme::titled(dialog, title), DialogWidth::Large, cx)
            .close_button(false)
            .overlay(can_close)
            .overlay_closable(can_dismiss)
            .on_cancel(move |_, _, cx| {
                if can_dismiss {
                    cancel.update(cx, |s, cx| s.close_server_connect(cx));
                }
                false
            })
            .on_ok(move |_, _, _| false);

        let app = self.app_state.clone();
        let back = secondary_button("server-connect-back")
            .label(if can_close { "Cancel" } else { "Open Settings" })
            .disabled(local_busy)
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
            let hint =
                if !crate::state::REMOTE_SERVERS_ENABLED || preferred == Some(ServerKind::Local) {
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
                                .label("Other Connections")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.show_recovery = false;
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
            Method::Remote => render_remote_coming_soon(&rush),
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
                v_flex()
                    .w_full()
                    .gap_3()
                    .child(guide_header(
                        "Start a Local Server",
                        if cfg!(target_os = "windows") {
                            "windows"
                        } else if cfg!(target_os = "macos") {
                            "macos"
                        } else {
                            "remote"
                        },
                        &rush,
                    ))
                    .when(!initialized, |el| {
                        el.child(crate::theme::note(
                            "Install the RushDino CLI using the setup guide. For a new server, open a terminal and run this once.",
                            &rush,
                        ))
                        .child(self.command("rushdino init", &rush, cx))
                    })
                    .child(crate::theme::note(
                        "Start the server in a terminal on this computer.",
                        &rush,
                    ))
                    .child(self.command("rushdino start", &rush, cx))
                    .when(cfg!(target_os = "macos"), |el| {
                        el.child(crate::theme::loading_line(
                            "Looking for a local server…",
                            &rush,
                        ))
                    })
                    .when(!cfg!(target_os = "macos"), |el| {
                        el.child(crate::theme::note(
                            "Reopen RushDino Desktop after installing the CLI.",
                            &rush,
                        ))
                    })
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
            .children(error)
            .children(saved_group)
            .child(method_choices(method, busy, &rush, cx))
            .child(panel);
        let frame = frame.child(body);

        let footer = match method {
            Method::Local if local_available => {
                let app = self.app_state.clone();
                footer.child(
                    connect_button("server-use-local", "Use Local Server", local_busy)
                        .disabled(busy)
                        .on_click(move |_, _, cx| app.update(cx, |s, cx| s.use_local_server(cx))),
                )
            }
            Method::Local | Method::Remote => footer,
        };
        frame.footer(footer)
    }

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
            (Method::Local, "This Computer"),
            (Method::Remote, "Remote Server"),
        ],
        method,
        rush,
        move |kind, _, cx| {
            view.update(cx, |this, cx| {
                this.method = Some(kind);
                cx.notify();
            })
        },
    )
    .fill(true)
    .disabled(busy)
}

fn render_remote_coming_soon(rush: &RushTheme) -> gpui::Div {
    v_flex()
        .w_full()
        .gap_2()
        .child(detail_list(
            [h_flex()
                .w_full()
                .py_3()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(
                            div()
                                .type_size(TYPE_SECONDARY)
                                .text_color(rush.text)
                                .child("Remote Server"),
                        )
                        .child(crate::theme::note(
                            "Connecting to a remote server is coming soon. Run RushDino on this computer for now.",
                            rush,
                        )),
                )
                .child(crate::theme::tag(
                    "Coming soon",
                    crate::theme::TagTone::Neutral,
                    rush,
                ))
                .into_any_element()],
            rush,
        ))
}

fn connect_button(id: &'static str, label: &'static str, busy: bool) -> ThemeButton {
    primary_button(id)
        .label(if busy { "Connecting…" } else { label })
        .disabled(busy)
}

fn compat_action(
    app_state: &Entity<AppState>,
    msg: Option<&str>,
    cx: &gpui::App,
) -> Option<crate::runtime::updates::decide::ButtonSpec> {
    let issue = crate::client::backend::CompatIssue::from_message(msg?)?;
    app_state.read(cx).compat_button(issue)
}

fn error_block(
    app_state: &Entity<AppState>,
    msg: &str,
    action: Option<crate::runtime::updates::decide::ButtonSpec>,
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
                .map(str::to_owned)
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
                .child(detail_heading("Saved Servers", rush)),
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
                .label("Setup Guide")
                .on_click(move |_, _, cx| {
                    cx.open_url(&format!("https://docs.rushdino.app/install/{page}"));
                }),
        )
}
