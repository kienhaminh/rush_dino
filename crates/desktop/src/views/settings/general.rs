use gpui::{
    Anchor, AnyElement, ClipboardItem, Context, InteractiveElement as _, IntoElement,
    ParentElement, StatefulInteractiveElement as _, Styled, div, prelude::FluentBuilder as _,
};
use gpui_component::{
    Disableable, Sizable as _,
    menu::{DropdownMenu as _, PopupMenuItem},
    switch::Switch,
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;
use serde_json::Value;

use crate::client::ServerKind;
use crate::fonts::MONO_FONT_FAMILY;
use crate::models::UpdateMode;
use crate::state::ServerStatus;
use crate::theme::{AppearancePreference, RushTheme, TYPE_MICRO, kv_row};

use super::SettingsView;
use super::components::{
    DotTone, GROUP_GAP, inline_feedback, page_header, segmented_control, settings_group,
    settings_row, soft_button, status_line,
};

/// How this desktop reaches a server elsewhere: its tailnet name, or HTTPS at its own address,
/// `pinned` when the server serves a certificate it made itself (`client::tls`).
pub(crate) fn network_label(api_url: Option<&str>, pinned: bool) -> &'static str {
    let host = api_url
        .and_then(|url| url.split("://").nth(1))
        .and_then(|rest| rest.split(['/', ':']).next())
        .unwrap_or_default();
    if host.ends_with(".ts.net") {
        "Tailscale"
    } else if pinned {
        "HTTPS, pinned certificate"
    } else {
        "HTTPS"
    }
}

/// The Connection row's second line: where the server runs and whether it can chat, or why it
/// can't be reached. The address, port and network show on hover instead.
pub(crate) fn connection_line(
    status: &ServerStatus,
    server_name: Option<&str>,
    chat_ready: Option<bool>,
) -> (DotTone, &'static str, Option<String>) {
    let (tone, label) = match status {
        ServerStatus::Ready(_) => (DotTone::Ok, "Connected"),
        ServerStatus::Starting => (DotTone::Live, "Connecting"),
        ServerStatus::Error(_) => (DotTone::Bad, "Can't connect"),
        ServerStatus::Stopped => (DotTone::Idle, "Stopped"),
        ServerStatus::Unconfigured => (DotTone::Idle, "Not connected"),
    };
    let mut parts: Vec<&str> = server_name.into_iter().collect();
    match status {
        ServerStatus::Ready(_) => match chat_ready {
            Some(true) => parts.push("Chat ready"),
            Some(false) => parts.push("Chat needs a model"),
            None => {}
        },
        ServerStatus::Error(err) => parts.push(err.as_str()),
        _ => {}
    }
    let detail = (!parts.is_empty()).then(|| parts.join(" · "));
    (tone, label, detail)
}

pub fn render_general_section(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let update_rows = render_update_rows(view, rush, cx);
    let state = view.app_state.read(cx);
    let appearance = state.appearance;
    let developer_mode = state.developer_mode;
    let server_status = state.server_status.clone();
    let chat_ready = state.health.as_ref().and_then(|h| h.chat_ready);
    let active_server = state.active_server.clone();
    let api_base_url = state.api.as_ref().map(|a| a.base_url.clone());
    let can_move_data = state.transfer_servers().len() >= 2;

    let app_for_appearance = view.app_state.clone();
    let theme_row = settings_row(
        "Theme",
        None,
        None,
        [segmented_control(
            "settings-appearance",
            &[
                (AppearancePreference::System, "System"),
                (AppearancePreference::Light, "Light"),
                (AppearancePreference::Dark, "Dark"),
            ],
            appearance,
            rush,
            move |pref, window, cx| {
                app_for_appearance.update(cx, |s, cx| s.set_appearance(pref, Some(window), cx));
            },
        )],
        rush,
    )
    .into_any_element();

    // Server group: one row says where the server is and whether it can chat; the rare actions
    // (reconnect, move data, copy the address) wait in its ⋯ menu.
    let (srv_tone, srv_label, srv_detail) = connection_line(
        &server_status,
        active_server.as_ref().map(|info| info.name.as_str()),
        chat_ready,
    );
    let connection_status = status_line(srv_tone, srv_label, srv_detail.as_deref(), false, rush);
    let remote = active_server
        .as_ref()
        .is_some_and(|s| s.kind == ServerKind::Remote);
    let hover = api_base_url
        .clone()
        .map(|address| match active_server.as_ref() {
            Some(info) if info.kind == ServerKind::Remote => format!(
                "{address} · {}",
                network_label(
                    info.api_url.as_deref(),
                    info.api_url
                        .as_deref()
                        .and_then(crate::client::tls::pin_for)
                        .is_some()
                )
            ),
            _ => address,
        });
    let connection_status = match hover {
        Some(text) => div()
            .id("settings-connection-status")
            .tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
            .child(connection_status)
            .into_any_element(),
        None => connection_status,
    };

    let switch_server_btn = soft_button("settings-server-switch", cx, rush)
        .label("Switch server")
        .on_click(cx.listener(|this, _, _, cx| {
            this.app_state.update(cx, |s, cx| s.open_server_connect(cx));
        }));
    let view_entity = cx.entity();
    let address = api_base_url.clone();
    let server_menu = crate::theme::action_icon("settings-server-more", KitIcon::Ellipsis, "More")
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            let entity = view_entity.clone();
            let mut menu =
                menu.min_w(gpui::px(180.0))
                    .item(PopupMenuItem::new("Reconnect").on_click(move |_, _, cx| {
                        entity.update(cx, |this, cx| {
                            this.app_state.update(cx, |s, cx| s.retry_connect(cx));
                        });
                    }));
            if can_move_data {
                let entity = view_entity.clone();
                menu = menu.item(PopupMenuItem::new("Move data…").on_click(
                    move |_, window, cx| {
                        entity.update(cx, |this, cx| this.open_move_data(window, cx));
                    },
                ));
            }
            if let Some(address) = address.clone() {
                menu = menu.item(
                    PopupMenuItem::new("Copy address").on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(address.clone()));
                    }),
                );
            }
            menu
        });
    let mut server_rows = vec![
        settings_row(
            "Connection",
            Some(connection_status),
            None,
            [
                switch_server_btn.into_any_element(),
                server_menu.into_any_element(),
            ],
            rush,
        )
        .into_any_element(),
    ];

    // A move sent to the background keeps a row until its report is read.
    if let Some((label, status)) = view
        .move_data
        .as_ref()
        .and_then(|data| data.background_status())
    {
        server_rows.push(
            settings_row(
                "Move data",
                None,
                Some(status),
                [soft_button("settings-move-data", cx, rush)
                    .label(label)
                    .on_click(cx.listener(|this, _, window, cx| this.open_move_data(window, cx)))
                    .into_any_element()],
                rush,
            )
            .into_any_element(),
        );
    }

    // Where a server elsewhere runs is a detail for Developer mode.
    if developer_mode
        && remote
        && let Some(host) = view.server_host.as_ref()
    {
        server_rows.push(
            settings_row(
                "Runs on",
                None,
                Some(format!("{} · Version {}", host.describe(), host.version)),
                std::iter::empty::<AnyElement>(),
                rush,
            )
            .into_any_element(),
        );
    }

    // The installed version and how it updates belong to the server it runs.
    server_rows.extend(update_rows);
    let server_group = settings_group(Some("Server"), None, None, server_rows, rush);

    let app_for_developer = view.app_state.clone();
    let developer_row = settings_row(
        "Developer mode",
        None,
        Some("Show technical details, message traces and extra Metrics tabs.".to_owned()),
        [Switch::new("settings-developer-mode")
            .checked(developer_mode)
            .small()
            .color(rush.accent)
            .on_change(move |checked: &bool, _, cx| {
                let on = *checked;
                app_for_developer.update(cx, |s, cx| s.set_developer_mode(on, cx));
            })
            .into_any_element()],
        rush,
    )
    .into_any_element();
    let desktop_row = render_desktop_update_row(view, rush, cx);
    let mut app_rows = vec![desktop_row, theme_row, developer_row];
    if let Some((message, is_error)) = view.desktop_update_feedback.as_ref() {
        app_rows.push(
            div()
                .py_3()
                .child(inline_feedback(message, *is_error, rush))
                .into_any_element(),
        );
    }
    let app_group = settings_group(Some("App"), None, None, app_rows, rush);

    v_flex()
        .w_full()
        .gap(GROUP_GAP)
        .child(page_header("General", rush))
        .child(server_group)
        .child(app_group)
        // Log level, data directory and the rest are tuning details (Developer mode).
        .when(developer_mode, |this| {
            this.child(render_config_summary_group(view, rush))
        })
        .into_any_element()
}

fn render_desktop_update_row(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let (tone, status) = if view.desktop_update_busy {
        (
            DotTone::Live,
            if view.desktop_update_downloading {
                "Preparing update"
            } else {
                "Checking for updates"
            },
        )
    } else if view
        .desktop_update_feedback
        .as_ref()
        .is_some_and(|(_, error)| *error)
    {
        (DotTone::Bad, "Update unavailable")
    } else if view.desktop_release.is_some() {
        (DotTone::Live, "Update available")
    } else if view.desktop_update_checked {
        (DotTone::Ok, "Up to date")
    } else {
        (DotTone::Idle, "Not checked")
    };
    let version = match view.desktop_release.as_ref() {
        Some(release) => format!("v{} → v{}", env!("CARGO_PKG_VERSION"), release.version),
        None => format!("v{}", env!("CARGO_PKG_VERSION")),
    };
    let check = crate::theme::action_icon(
        "settings-desktop-update-check",
        KitIcon::RotateCw,
        "Check for desktop updates",
    )
    .loading(view.desktop_update_busy && !view.desktop_update_downloading)
    .disabled(view.desktop_update_busy)
    .on_click(cx.listener(|this, _, _, cx| this.check_desktop_updates(cx)));
    let mut actions = vec![check.into_any_element()];
    if view.desktop_release.is_some() {
        actions.push(
            soft_button("settings-desktop-update-install", cx, rush)
                .label("Update desktop app")
                .disabled(view.desktop_update_busy)
                .on_click(
                    cx.listener(|this, _, window, cx| this.download_desktop_update(window, cx)),
                )
                .into_any_element(),
        );
    }
    settings_row(
        "Desktop version",
        Some(status_line(tone, status, Some(&version), true, rush)),
        None,
        actions,
        rush,
    )
    .into_any_element()
}

/// Read-only summary of the server configuration from GET /api/config.
fn render_config_summary_group(view: &SettingsView, rush: &RushTheme) -> gpui::Div {
    let content: AnyElement = if let Some(cfg) = view.config.as_ref() {
        let text_at = |pointer: &str, fallback: &str| {
            cfg.pointer(pointer)
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(fallback)
                .to_owned()
        };
        let log_level = text_at("/log_level", "—");
        let thinking = text_at("/agent/thinking_level", "Default");
        let data_dir = text_at("/data_dir", "—");
        let max_ctx = cfg
            .pointer("/agent/max_context_tokens")
            .and_then(Value::as_u64)
            .map(|n| n.to_string())
            .unwrap_or_else(|| "Default".to_owned());

        v_flex()
            .w_full()
            .py_2()
            .child(kv_row("Log level", log_level, rush))
            .child(kv_row("Thinking level", thinking, rush))
            .child(kv_row("Max context tokens", max_ctx, rush))
            .child(kv_row(
                "Data directory",
                div().font_family(MONO_FONT_FAMILY).child(data_dir),
                rush,
            ))
            .into_any_element()
    } else {
        div()
            .py_3()
            .text_size(TYPE_MICRO)
            .text_color(rush.text_subtle)
            .child(if view.loading_data {
                "Loading server configuration…"
            } else {
                "Server configuration unavailable."
            })
            .into_any_element()
    };

    settings_group(Some("Configuration"), None, None, [content], rush)
}

/// The server's version row: whether it is up to date, Install update or Retry update when one
/// waits, and a ⋯ menu to check now or choose how updates arrive. Problems follow on their own
/// line; receipts and dates are details for Developer mode.
fn render_update_rows(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> Vec<AnyElement> {
    let state = view.app_state.read(cx);
    let has_api = state.api.is_some();
    let developer_mode = state.developer_mode;
    let health_version = state.health.as_ref().and_then(|h| h.version.clone());
    let status = view.update_status.as_ref();

    let (tone, summary) = match status {
        _ if view.update_checking => (DotTone::Live, "Checking for updates"),
        Some(s) if s.interrupted_install.is_some() => (DotTone::Bad, "Repair required"),
        Some(s) if s.failure.is_some() => (DotTone::Bad, "Update failed"),
        Some(s) if s.apply_requested => (DotTone::Live, "Installing update"),
        Some(s) if s.staged.is_some() => (DotTone::Live, "Update ready"),
        Some(_) => (DotTone::Ok, "Up to date"),
        None if has_api && view.loading_data => (DotTone::Live, "Checking status"),
        None => (DotTone::Idle, "Status unavailable"),
    };

    let current_version = status.map(|s| s.current_version.clone()).or(health_version);
    let version_detail = match (
        current_version.as_deref(),
        status.and_then(|s| s.staged.as_ref()),
    ) {
        (Some(cur), Some(staged)) => Some(format!("v{cur} → v{}", staged.version)),
        (Some(cur), None) => Some(format!("v{cur}")),
        (None, Some(staged)) => Some(format!("Staged v{}", staged.version)),
        (None, None) => None,
    };

    // At rest the row says only what someone can act on: a failed check. The hold, receipts,
    // dates and install layout are for Developer mode.
    let mut detail_parts: Vec<String> = Vec::new();
    if let Some(check) = status.and_then(|s| s.last_check.as_ref())
        && let Some(err) = check.error.as_deref()
    {
        detail_parts.push(format!("Couldn't check for updates: {err}"));
    }
    if developer_mode && let Some(s) = status {
        if let Some(held) = s.held_version.as_deref() {
            detail_parts.push(format!("Held on v{held}; automatic upgrades are skipped"));
        }
        if let Some(last) = s.last_update.as_ref() {
            detail_parts.push(format!(
                "Last installed v{} ({})",
                last.version, last.status
            ));
        }
        if let Some(check) = s.last_check.as_ref().filter(|c| c.error.is_none()) {
            let short_ts = check.at.split('T').next().unwrap_or(&check.at);
            detail_parts.push(format!("Last checked {short_ts}"));
        }
        if !s.managed_service || !s.install_supported {
            detail_parts.push("Installs on its own only as a managed service.".to_owned());
        }
    }

    let can_install = status.is_some_and(|s| s.managed_service && s.install_supported);
    let mut actions: Vec<AnyElement> = Vec::new();
    if let Some(s) = status
        && can_install
        && s.interrupted_install.is_none()
    {
        if s.failure.is_some() {
            actions.push(
                soft_button("settings-updates-retry", cx, rush)
                    .label("Retry update")
                    .disabled(view.update_busy || !has_api)
                    .on_click(cx.listener(|this, _, _, cx| this.retry_update(cx)))
                    .into_any_element(),
            );
        } else if s.staged.is_some() && !s.apply_requested {
            actions.push(
                soft_button("settings-updates-install", cx, rush)
                    .label("Install update")
                    .disabled(view.update_busy || !has_api)
                    .on_click(cx.listener(|this, _, _, cx| this.install_server_update(cx)))
                    .into_any_element(),
            );
        }
    }

    let view_entity = cx.entity();
    let active_mode = status.map(|s| s.mode.unwrap_or(s.effective_mode));
    let can_check = has_api && !view.update_busy;
    actions.push(
        crate::theme::action_icon("settings-updates-more", KitIcon::Ellipsis, "Updates")
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let entity = view_entity.clone();
                let mut menu = menu.min_w(gpui::px(200.0)).item(
                    PopupMenuItem::new("Check for updates")
                        .disabled(!can_check)
                        .on_click(move |_, _, cx| {
                            entity.update(cx, |this, cx| this.check_updates(cx));
                        }),
                );
                if let Some(active) = active_mode {
                    menu = menu.separator().label("Updates");
                    for (mode, label) in [
                        (UpdateMode::Auto, "Install automatically"),
                        (UpdateMode::Download, "Download only"),
                        (UpdateMode::Off, "Off"),
                    ] {
                        let entity = view_entity.clone();
                        menu =
                            menu.item(PopupMenuItem::new(label).checked(mode == active).on_click(
                                move |_, _, cx| {
                                    entity.update(cx, |this, cx| this.set_update_mode(mode, cx));
                                },
                            ));
                    }
                }
                menu
            })
            .into_any_element(),
    );

    let mut rows = vec![
        settings_row(
            "Server version",
            Some(status_line(
                tone,
                summary,
                version_detail.as_deref(),
                true,
                rush,
            )),
            (!detail_parts.is_empty()).then(|| detail_parts.join(" · ")),
            actions,
            rush,
        )
        .into_any_element(),
    ];

    if let Some(s) = status {
        if let Some(interrupted) = s.interrupted_install.as_ref() {
            rows.push(
                div()
                    .py_3()
                    .child(inline_feedback(
                        &format!(
                            "Interrupted update to v{} during `{}`. Inspect status and run `rushdino updates repair` on the host before retrying.",
                            interrupted.version, interrupted.phase
                        ),
                        true,
                        rush,
                    ))
                    .into_any_element(),
            );
        } else if let Some(fail) = s.failure.as_ref() {
            rows.push(
                div()
                    .py_3()
                    .child(inline_feedback(
                        &format!("v{}: {}", fail.version, fail.message),
                        true,
                        rush,
                    ))
                    .into_any_element(),
            );
        }
    }

    if let Some((msg, is_err)) = view.update_feedback.as_ref() {
        rows.push(
            div()
                .py_3()
                .child(inline_feedback(msg, *is_err, rush))
                .into_any_element(),
        );
    }

    rows
}
