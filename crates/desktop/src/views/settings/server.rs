use gpui::{
    Anchor, AnyElement, ClipboardItem, Context, InteractiveElement as _, IntoElement,
    ParentElement, StatefulInteractiveElement as _, Styled, div, prelude::FluentBuilder as _,
};
use gpui_component::{
    Disableable,
    menu::{DropdownMenu as _, PopupMenuItem},
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;
use serde_json::Value;

use crate::client::ServerKind;
use crate::fonts::MONO_FONT_FAMILY;
use crate::models::UpdateMode;
use crate::state::ServerStatus;
use crate::theme::{RushTheme, TYPE_MICRO, detail_list, kv_row, secondary_button};
use crate::updates::decide::{ServerPlacement, server_offer};

pub(super) mod devices;
pub(super) mod export_chats;
pub(super) mod move_data;

use super::SettingsView;
use super::components::{
    DotTone, GROUP_GAP, inline_feedback, page_header, settings_group, settings_row, status_line,
};
use crate::theme::TypeScale as _;

/// How this desktop reaches a server elsewhere: its tailnet name, or HTTPS at its own address,
/// `pinned` when the server serves a certificate it made itself (`client::tls`).
pub(crate) fn network_label(api_url: Option<&str>, pinned: bool) -> &'static str {
    if api_url.is_some_and(crate::client::discovery::is_tailnet_url) {
        "Tailscale"
    } else if pinned {
        "HTTPS, pinned certificate"
    } else {
        "HTTPS"
    }
}

/// The server row's second line: whether the app reaches the server and whether it can chat, or
/// why it can't be reached. The server's name is the row's label; the address, port and network
/// show on hover instead.
pub(crate) fn connection_line(
    status: &ServerStatus,
    chat_ready: Option<bool>,
) -> (DotTone, &'static str, Option<String>) {
    let (tone, label) = match status {
        ServerStatus::Ready(_) => (DotTone::Ok, "Connected"),
        ServerStatus::Starting => (DotTone::Live, "Connecting"),
        ServerStatus::Error(_) => (DotTone::Bad, "Can't connect"),
        ServerStatus::Stopped => (DotTone::Idle, "Stopped"),
        ServerStatus::Unconfigured => (DotTone::Idle, "Not connected"),
    };
    let detail = match status {
        ServerStatus::Ready(_) => match chat_ready {
            Some(true) => Some("Chat ready".to_owned()),
            Some(false) => Some("Chat needs a model".to_owned()),
            None => None,
        },
        ServerStatus::Error(err) if !err.trim().is_empty() => Some(err.clone()),
        _ => None,
    };
    (tone, label, detail)
}

/// Settings › Server: the server this desktop talks to (where it is, whether it can chat, its
/// version and updates), then on a server elsewhere the computers it lets in. The rare actions
/// wait in ⋯ menus; tuning details follow in Developer mode.
pub fn render_server_section(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let update_rows = render_update_rows(view, rush, cx);
    let computers = devices::render_computers(view, rush, cx);
    let state = view.app_state.read(cx);
    let developer_mode = state.developer_mode;
    let server_status = state.server_status.clone();
    let chat_ready = state.health.as_ref().and_then(|h| h.chat_ready);
    let active_server = state.active_server.clone();
    let api_base_url = state.api.as_ref().map(|a| a.base_url.clone());
    let can_move_data = state.transfer_servers().len() >= 2;
    let can_export = state.api.is_some() && matches!(state.server_status, ServerStatus::Ready(_));

    // One row names the server and says whether it can chat; the rare actions (reconnect, move
    // data, export chats, copy the address) wait in its ⋯ menu.
    let (srv_tone, srv_label, srv_detail) = connection_line(&server_status, chat_ready);
    let server_name = active_server
        .as_ref()
        .map(|info| info.name.clone())
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| "Server".to_owned());
    let connection_status = status_line(srv_tone, srv_label, srv_detail.as_deref(), false, rush);
    let remote = active_server
        .as_ref()
        .is_some_and(|s| s.kind == ServerKind::Remote);
    let hover = api_base_url
        .clone()
        .map(|address| match active_server.as_ref() {
            Some(info) if info.kind == ServerKind::Remote => format!(
                "{address}, {}",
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

    let switch_server_btn = secondary_button("settings-server-switch")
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
            if can_export {
                let entity = view_entity.clone();
                menu = menu.item(
                    PopupMenuItem::new("Export chats…").on_click(move |_, _, cx| {
                        entity.update(cx, |this, cx| this.open_export_chats(cx));
                    }),
                );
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
    let mut actions = Vec::new();
    if matches!(
        server_status,
        ServerStatus::Error(_) | ServerStatus::Stopped
    ) {
        actions.push(
            crate::theme::primary_button("settings-reconnect")
                .label("Reconnect")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.app_state.update(cx, |s, cx| s.retry_connect(cx));
                }))
                .into_any_element(),
        );
    }
    actions.extend([
        switch_server_btn.into_any_element(),
        server_menu.into_any_element(),
    ]);
    let mut server_rows = vec![
        settings_row(server_name, Some(connection_status), None, actions, rush).into_any_element(),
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
                [secondary_button("settings-move-data")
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
                Some(format!("{}, version {}", host.describe(), host.version)),
                std::iter::empty::<AnyElement>(),
                rush,
            )
            .into_any_element(),
        );
    }

    // The installed version and how it updates belong to the server it runs.
    server_rows.extend(update_rows);
    let server_group = detail_list(server_rows, rush);

    v_flex()
        .w_full()
        .gap(GROUP_GAP)
        .child(page_header("Server", rush))
        .child(server_group)
        .children(computers)
        .child(view.retention_section(rush, cx))
        // Log level, data directory and the rest are tuning details (Developer mode).
        .when(developer_mode, |this| {
            this.child(render_config_summary_group(view, rush))
        })
        .into_any_element()
}

/// Read-only summary of the server configuration from GET /api/config.
fn render_config_summary_group(view: &SettingsView, rush: &RushTheme) -> gpui::Div {
    let content = if let Some(cfg) = view.config.as_ref() {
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

        vec![
            kv_row("Log level", log_level, rush).into_any_element(),
            kv_row("Thinking level", thinking, rush).into_any_element(),
            kv_row("Max context tokens", max_ctx, rush).into_any_element(),
            kv_row(
                "Data directory",
                div().font_family(MONO_FONT_FAMILY).child(data_dir),
                rush,
            )
            .into_any_element(),
        ]
    } else {
        vec![
            div()
                .py_3()
                .type_size(TYPE_MICRO)
                .text_color(rush.text_subtle)
                .child(if view.loading_data {
                    "Loading server configuration…"
                } else {
                    "Server configuration unavailable."
                })
                .into_any_element(),
        ]
    };

    settings_group(Some("Configuration"), None, None, content, rush)
}

/// The server's version row: whether it is up to date, and when a newer version is out the one
/// way its placement installs it ([`server_offer`]: Install update, Update app, Update now, or
/// the image tag or command to copy), Retry update after a failure, and a ⋯ menu to check now
/// or, on a service, choose how updates arrive. Problems follow on their own line; receipts and
/// dates are details for Developer mode.
fn render_update_rows(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> Vec<AnyElement> {
    let state = view.app_state.read(cx);
    let has_api = state.api.is_some();
    let developer_mode = state.developer_mode;
    let health_version = state.health.as_ref().and_then(|h| h.version.clone());
    let inputs = state.update_inputs();
    let managed = inputs.placement == Some(ServerPlacement::Managed);
    let offer = server_offer(&inputs);
    let updates = &state.updates;
    let status_owned = updates.server_status.clone();
    let status = status_owned.as_ref();
    let (update_busy, update_checking) = (updates.server_busy, updates.checking);
    let update_feedback = updates.feedback.clone();

    let (tone, summary) = match status {
        _ if update_checking => (DotTone::Live, "Checking for updates"),
        Some(s)
            if s.hosted_update.as_ref().is_some_and(|h| h.pending)
                || (s.hosted_update.is_some() && update_busy) =>
        {
            (DotTone::Live, "Updating server")
        }
        // A deploy integration offers Update now only for a newer release; otherwise the server
        // already runs the latest one. Old failure receipts don't apply to a hosted deploy.
        Some(s) if s.hosted_update.is_some() && offer.is_some() => {
            (DotTone::Live, "Update available")
        }
        Some(s) if s.hosted_update.is_some() => (DotTone::Ok, "Up to date"),
        Some(s) if s.interrupted_install.is_some() => (DotTone::Bad, "Repair required"),
        Some(s) if s.failure.is_some() => (DotTone::Bad, "Update failed"),
        Some(s) if s.apply_requested => (DotTone::Live, "Installing update"),
        Some(_) if offer.as_ref().is_some_and(|o| o.ready) => (DotTone::Live, "Update ready"),
        Some(_) if offer.is_some() => (DotTone::Live, "Update available"),
        Some(_) => (DotTone::Ok, "Up to date"),
        None if has_api && view.loading_data => (DotTone::Live, "Checking status"),
        None => (DotTone::Idle, "Status unavailable"),
    };

    let current_version = status.map(|s| s.current_version.clone()).or(health_version);
    let version_detail = match (current_version.as_deref(), offer.as_ref()) {
        (Some(cur), Some(offer)) => Some(format!("v{cur} → v{}", offer.to)),
        (Some(cur), None) => Some(format!("v{cur}")),
        (None, _) => None,
    };

    // At rest the row says only what someone can act on: how a newer version gets installed, a
    // failed check. The hold, receipts, dates and install layout are for Developer mode.
    let mut detail_parts: Vec<String> = Vec::new();
    if let Some(hint) = offer.as_ref().and_then(|o| o.hint.clone()) {
        detail_parts.push(hint);
    }
    if let Some(check) = status
        .filter(|s| s.hosted_update.is_none())
        .and_then(|s| s.last_check.as_ref())
        && let Some(err) = check.error.as_deref()
    {
        detail_parts.push(format!("Couldn't check for updates: {err}"));
    }
    if developer_mode && let Some(s) = status.filter(|s| s.hosted_update.is_none()) {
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
        if !managed && offer.is_none() {
            detail_parts.push("Installs on its own only as a managed service.".to_owned());
        }
    }

    let can_install = managed && status.is_some_and(|s| s.hosted_update.is_none());
    let mut actions: Vec<AnyElement> = Vec::new();
    if let Some(hosted) = status.and_then(|s| s.hosted_update.as_ref())
        && offer.is_some()
    {
        let app_state = view.app_state.clone();
        actions.push(
            secondary_button("settings-hosted-update")
                .label("Update now")
                .disabled(update_busy || update_checking || !has_api || hosted.pending)
                .on_click(move |_, window, cx| {
                    crate::shell::updates::confirm_hosted_update(
                        app_state.clone(),
                        false,
                        window,
                        cx,
                    )
                })
                .into_any_element(),
        );
    }
    if let Some(s) = status
        && can_install
        && s.interrupted_install.is_none()
    {
        if s.failure.is_some() {
            actions.push(
                secondary_button("settings-updates-retry")
                    .label("Retry update")
                    .disabled(update_busy || !has_api)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.app_state.update(cx, |s, cx| s.retry_server_update(cx))
                    }))
                    .into_any_element(),
            );
        } else if offer.is_some() && !s.apply_requested {
            actions.push(
                secondary_button("settings-updates-install")
                    .label("Update now")
                    .disabled(update_busy || !has_api)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.app_state
                            .update(cx, |s, cx| s.install_server_update(false, cx))
                    }))
                    .into_any_element(),
            );
        }
    }
    // Every other placement: the offer's one action (Update app, or what to copy for its host).
    // A hosted deploy and a service already have theirs above.
    if !managed
        && status.is_some_and(|s| s.hosted_update.is_none())
        && let Some(spec) = offer.as_ref().and_then(|o| o.action.clone())
    {
        let action = spec.action.clone();
        let busy = inputs.app == crate::updates::AppPhase::Working;
        actions.push(
            secondary_button("settings-updates-offer")
                .label(spec.label)
                .disabled(busy)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let action = action.clone();
                    this.app_state
                        .update(cx, |s, cx| s.run_update_action(action, cx))
                }))
                .into_any_element(),
        );
    }

    let app_state = view.app_state.clone();
    // Only a service installs on its own, so only a service offers how updates arrive.
    let active_mode = status
        .filter(|s| managed && s.hosted_update.is_none())
        .map(|s| s.mode.unwrap_or(s.effective_mode));
    let can_check = has_api && !update_busy && !update_checking;
    actions.push(
        crate::theme::action_icon("settings-updates-more", KitIcon::Ellipsis, "Updates")
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let state = app_state.clone();
                let mut menu = menu.min_w(gpui::px(200.0)).item(
                    PopupMenuItem::new("Check for updates")
                        .disabled(!can_check)
                        .on_click(move |_, _, cx| {
                            state.update(cx, |s, cx| s.check_for_updates(false, cx));
                        }),
                );
                if let Some(active) = active_mode {
                    menu = menu.separator().label("Updates");
                    for (mode, label) in [
                        (UpdateMode::Auto, "Install automatically"),
                        (UpdateMode::Download, "Download only"),
                        (UpdateMode::Off, "Off"),
                    ] {
                        let state = app_state.clone();
                        menu =
                            menu.item(PopupMenuItem::new(label).checked(mode == active).on_click(
                                move |_, _, cx| {
                                    state.update(cx, |s, cx| s.set_server_update_mode(mode, cx));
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
            "Version",
            Some(status_line(
                tone,
                summary,
                version_detail.as_deref(),
                true,
                rush,
            )),
            (!detail_parts.is_empty()).then(|| detail_parts.join(", ")),
            actions,
            rush,
        )
        .into_any_element(),
    ];

    if let Some(s) = status.filter(|s| s.hosted_update.is_none()) {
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

    if let Some((msg, is_err)) = update_feedback.as_ref() {
        rows.push(
            div()
                .py_3()
                .child(inline_feedback(msg, *is_err, rush))
                .into_any_element(),
        );
    }

    rows
}
