use gpui::{
    Anchor, AnyElement, ClipboardItem, Context, InteractiveElement as _, IntoElement,
    ParentElement, StatefulInteractiveElement as _, Styled, div, prelude::FluentBuilder as _,
};
use gpui_component::{tooltip::Tooltip, v_flex};
use gpui_kit_assets::IconName as KitIcon;
use serde_json::Value;

use crate::client::ServerKind;
use crate::platform::fonts::MONO_FONT_FAMILY;
use crate::state::ServerStatus;
use crate::theme::menu::{DropdownMenu as _, MenuItem};
use crate::theme::{RushTheme, TYPE_MICRO, grouped_rows, kv_row, secondary_button};

use super::SettingsView;
use super::components::{
    DotTone, GROUP_GAP, page_header, settings_group, settings_row, status_line,
};
use crate::theme::TypeScale as _;

/// The server row's second line: whether the app reaches the server and whether it can chat, or
/// why it can't be reached.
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

/// Settings › Server: the connected server, its version, and Developer-mode configuration summary.
pub fn render_server_section(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let state = view.app_state.read(cx);
    let developer_mode = state.developer_mode;
    let server_status = state.server_status.clone();
    let chat_ready = state.health.as_ref().and_then(|h| h.chat_ready);
    let server_version = state.health.as_ref().and_then(|h| h.version.clone());
    let server_behind = state.server_behind_app();
    let active_server = state.active_server.clone();
    let api_base_url = state.api.as_ref().map(|a| a.base_url.clone());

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
    let connection_status = match api_base_url.clone() {
        Some(text) => div()
            .id("settings-connection-status")
            .tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
            .child(connection_status)
            .into_any_element(),
        None => connection_status,
    };

    let switch_server_btn = crate::state::REMOTE_SERVERS_ENABLED.then(|| {
        secondary_button("settings-server-switch")
            .label("Switch Server")
            .on_click(cx.listener(|this, _, _, cx| {
                this.app_state.update(cx, |s, cx| s.open_server_connect(cx));
            }))
    });
    let view_entity = cx.entity();
    let address = api_base_url.clone();
    let server_menu = crate::theme::action_icon("settings-server-more", KitIcon::Ellipsis, "More")
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            let entity = view_entity.clone();
            let mut menu = menu
                .min_w(gpui::px(180.0))
                .item(MenuItem::new("Reconnect").on_click(move |_, _, cx| {
                    entity.update(cx, |this, cx| {
                        this.app_state.update(cx, |s, cx| s.retry_connect(cx));
                    });
                }));
            if let Some(address) = address.clone() {
                menu = menu.item(MenuItem::new("Copy Address").on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(address.clone()));
                }));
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
    if let Some(switch_server_btn) = switch_server_btn {
        actions.push(switch_server_btn.into_any_element());
    }
    actions.push(server_menu.into_any_element());
    let mut server_rows = vec![
        settings_row(server_name, Some(connection_status), None, actions, rush).into_any_element(),
    ];

    if !crate::state::REMOTE_SERVERS_ENABLED {
        server_rows.push(
            settings_row(
                "Remote server",
                None,
                Some("Connect to RushDino on another computer or VPS.".to_owned()),
                [
                    crate::theme::tag("Coming soon", crate::theme::TagTone::Neutral, rush)
                        .into_any_element(),
                ],
                rush,
            )
            .into_any_element(),
        );
    }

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

    let (ver_tone, ver_label) = if server_behind {
        (DotTone::Bad, "Server compatibility issue")
    } else if server_version.is_some() {
        (DotTone::Ok, "Running")
    } else {
        (DotTone::Idle, "Unavailable")
    };
    let ver_detail = server_version.map(|v| format!("v{v}"));
    server_rows.push(
        settings_row(
            "Version",
            Some(status_line(
                ver_tone,
                ver_label,
                ver_detail.as_deref(),
                true,
                rush,
            )),
            None,
            std::iter::empty::<AnyElement>(),
            rush,
        )
        .into_any_element(),
    );

    let server_group = grouped_rows(server_rows, rush);

    v_flex()
        .w_full()
        .gap(GROUP_GAP)
        .child(page_header("Server", rush))
        .child(server_group)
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
