//! Settings › MCP servers: the servers the operator adds by their address, kept apart from the
//! ready-made connectors because each person's list is their own and grows with them. One row
//! per server (its state, tools and host), a ⋯ menu to edit, sign out, review changed tools or
//! remove it, and a last row that adds one. Adding and editing open small dialogs.

use gpui::{
    Anchor, AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement,
    StatefulInteractiveElement as _, Styled, div, px,
};
use gpui_component::menu::PopupMenuItem;
use gpui_component::{Disableable as _, Icon, input::Input, menu::DropdownMenu as _, v_flex};
use gpui_kit_assets::IconName as KitIcon;
use reqwest::Url;

use crate::theme::{RushTheme, TYPE_SECONDARY, action_icon, field_control};

use super::SettingsView;
use super::components::{
    DotTone, inline_feedback, page_title_row, settings_add_row, settings_group,
    settings_row_with_leading, soft_button, status_line,
};
use super::connectors::{
    Connector, ConnectorState, Panel, ROW_INSET, ServerAuth, initial, is_ready_made, loaded_list,
    matches_search, render_connector_panel, shows_search, text_mark,
};

/// A server's letter mark in its row.
const ROW_MARK: f32 = 24.0;
const SEARCH_WIDTH: f32 = 220.0;

/// The servers the operator added by address: every connector not made from a ready-made one.
pub fn own_servers<'a>(
    list: &'a [Connector],
    presets: &[super::connectors::Preset],
) -> Vec<&'a Connector> {
    list.iter().filter(|c| !is_ready_made(c, presets)).collect()
}

/// The host (and port, when it names one) of a server's address, which tells servers apart
/// without the whole URL; the address itself when it does not parse.
pub fn host(url: &str) -> String {
    match Url::parse(url) {
        Ok(parsed) => match (parsed.host_str(), parsed.port()) {
            (Some(host), Some(port)) => format!("{host}:{port}"),
            (Some(host), None) => host.to_owned(),
            _ => url.to_owned(),
        },
        Err(_) => url.to_owned(),
    }
}

/// What follows a server's state on its row: its tools and host while it works, the server's
/// reason when it failed, else its host.
pub fn server_detail(server: &Connector, signing_in: bool) -> String {
    let host = host(&server.url);
    if signing_in {
        return "Finish signing in in your browser.".to_owned();
    }
    match &server.state {
        ConnectorState::Connected => format!("{} · {host}", server.tools_label()),
        ConnectorState::Error(message) if !message.trim().is_empty() => message.clone(),
        _ => host,
    }
}

pub fn render_mcp_servers_section(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let query = view
        .connectors
        .server_search_input
        .read(cx)
        .value()
        .trim()
        .to_owned();
    let count = match view.connectors.list.as_ref() {
        Some(Ok(list)) => own_servers(list, &view.connectors.presets).len(),
        _ => 0,
    };
    let search = shows_search(count, &query).then(|| {
        div()
            .w(px(SEARCH_WIDTH))
            .flex_shrink_0()
            .child(
                field_control(Input::new(&view.connectors.server_search_input))
                    .cleanable(true)
                    .prefix(
                        Icon::new(KitIcon::Search)
                            .size(px(14.0))
                            .text_color(rush.icon),
                    ),
            )
            .into_any_element()
    });
    let header = v_flex()
        .gap_1()
        .child(page_title_row("MCP servers", search, rush))
        .child(
            div()
                .text_size(TYPE_SECONDARY)
                .text_color(rush.text_muted)
                .child("Servers you add by their address. Their tools are available to every bot."),
        );
    let mut root = v_flex().w_full().gap_6().child(header);
    if let Some((message, is_error)) = view.connectors.feedback.as_ref() {
        root = root.child(inline_feedback(message, *is_error, rush));
    }
    let list = match loaded_list(view, "Loading servers…", rush, cx) {
        Ok(list) => list,
        Err(stand_in) => return root.child(stand_in).into_any_element(),
    };
    let servers = own_servers(list, &view.connectors.presets);
    let mut rows: Vec<AnyElement> = Vec::new();
    if servers.is_empty() {
        rows.push(
            settings_row_with_leading(
                None,
                "No servers yet",
                None,
                Some(
                    "Add one by its address, such as a tool you run or your team's wiki."
                        .to_owned(),
                ),
                [],
                rush,
            )
            .into_any_element(),
        );
    }
    let shown: Vec<&Connector> = servers
        .into_iter()
        .filter(|server| matches_search(&query, &[&server.name, &server.url]))
        .collect();
    if count > 0 && shown.is_empty() {
        rows.push(
            settings_row_with_leading(None, "No servers match your search.", None, None, [], rush)
                .into_any_element(),
        );
    }
    for (idx, server) in shown.into_iter().enumerate() {
        rows.push(server_row(view, idx, server, rush, cx));
    }
    rows.push(
        settings_add_row("mcp-server-add", "Add a server", rush)
            .on_click(cx.listener(|this, _, _, cx| {
                this.connectors.confirm_remove = None;
                this.connectors.feedback = None;
                this.connectors.custom_auth = ServerAuth::None;
                this.connectors.panel = Some(Panel::Custom);
                cx.notify();
            }))
            .into_any_element(),
    );
    // The confirmation box reaches past the list's edges on Connectors; here it lines up.
    let confirm =
        render_connector_panel(view, rush, cx).map(|panel| div().mx(px(ROW_INSET)).child(panel));
    root.child(
        v_flex()
            .w_full()
            .gap_3()
            .child(settings_group(None, None, None, rows, rush))
            .children(confirm),
    )
    .into_any_element()
}

fn server_row(
    view: &SettingsView,
    idx: usize,
    server: &Connector,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let state = &view.connectors;
    let signing_in = state.signing_in.as_deref() == Some(server.name.as_str());
    let tone = if signing_in {
        DotTone::Live
    } else {
        server.state.tone()
    };
    let mut trailing: Vec<AnyElement> = Vec::new();
    if signing_in {
        trailing.push(
            action_icon(
                ("mcp-server-sign-in-cancel", idx),
                KitIcon::X,
                "Cancel sign-in",
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.connectors.cancel_sign_in();
                cx.notify();
            }))
            .into_any_element(),
        );
    } else if server.oauth && !server.signed_in {
        let target = server.name.clone();
        trailing.push(
            soft_button(("mcp-server-sign-in", idx), cx, rush)
                .label("Sign in")
                .disabled(state.busy)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.sign_in_connector(target.clone(), cx);
                }))
                .into_any_element(),
        );
    }
    let entity = cx.entity();
    let name = server.name.clone();
    let can_sign_out = server.oauth && server.signed_in;
    let tools_changed = !server.tools_changed.is_empty();
    let danger = rush.danger;
    trailing.push(
        action_icon(
            ("mcp-server-more", idx),
            KitIcon::Ellipsis,
            format!("More for {name}"),
        )
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            let mut menu = menu.min_w(px(160.0));
            let (target, view) = (name.clone(), entity.clone());
            menu = menu.item(PopupMenuItem::new("Edit…").on_click(move |_, window, cx| {
                let target = target.clone();
                view.update(cx, |this, cx| this.open_edit_server(target, window, cx));
            }));
            if tools_changed {
                let (target, view) = (name.clone(), entity.clone());
                menu = menu.item(PopupMenuItem::new("Mark tools reviewed").on_click(
                    move |_, _, cx| {
                        let target = target.clone();
                        view.update(cx, |this, cx| {
                            this.mark_connector_tools_reviewed(target, cx)
                        });
                    },
                ));
            }
            if can_sign_out {
                let (target, view) = (name.clone(), entity.clone());
                menu = menu.item(PopupMenuItem::new("Sign out").on_click(move |_, _, cx| {
                    let target = target.clone();
                    view.update(cx, |this, cx| this.sign_out_connector(target, cx));
                }));
            }
            let (target, view) = (name.clone(), entity.clone());
            menu.item(
                PopupMenuItem::element(move |_, _| div().text_color(danger).child("Remove server"))
                    .on_click(move |_, _, cx| {
                        let target = target.clone();
                        view.update(cx, |this, cx| {
                            this.connectors.panel = None;
                            this.connectors.confirm_remove = Some(target);
                            cx.notify();
                        });
                    }),
            )
        })
        .into_any_element(),
    );
    let label = if signing_in {
        "Signing in"
    } else {
        server.state.label()
    };
    div()
        .id(("mcp-server-row", idx))
        .w_full()
        .child(settings_row_with_leading(
            Some(text_mark(initial(&server.name), ROW_MARK, 0.45, rush)),
            server.name.clone(),
            Some(status_line(
                tone,
                label,
                Some(&server_detail(server, signing_in)),
                false,
                rush,
            )),
            None,
            trailing,
            rush,
        ))
        .into_any_element()
}
