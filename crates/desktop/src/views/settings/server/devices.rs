//! Settings › Server › Computers, shown while connected to a remote server: the desktops that
//! hold a key of their own (`GET /api/devices`), pairing codes waiting for approval (`GET
//! /api/pair/requests`), and one-time connect codes for another computer.

use std::time::{Duration, Instant};

use gpui::{
    Anchor, AnyElement, AppContext as _, ClipboardItem, Context, Entity, IntoElement,
    ParentElement, StatefulInteractiveElement as _, Styled, Window, div, px,
};
use gpui_component::{
    Disableable as _, Icon, h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;
use reqwest::Method;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::client::{ApiClient, ServerKind, connect::ConnectCode};
use crate::platform::fonts::MONO_FONT_FAMILY;
use crate::state::{AppState, NavSection};
use crate::theme::menu::{DropdownMenu as _, MenuItem};
use crate::theme::{
    RushTheme, TYPE_MICRO, action_icon, field_control, ghost_button, secondary_button,
};

use crate::theme::TypeScale as _;
use crate::views::settings::SettingsView;
use crate::views::settings::components::{
    DotTone, ROW_MIN_HEIGHT, inline_feedback, settings_add_row, settings_group, settings_row,
    settings_row_with_leading, status_line,
};

pub const DEVICES_REFRESH: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceEntry {
    pub id: String,
    pub name: String,
    pub created_at: i64,
    #[serde(default)]
    pub last_seen_at: Option<i64>,
    #[serde(default)]
    pub revoked_at: Option<i64>,
    /// The desktop making the request.
    #[serde(default)]
    pub current: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairRequestEntry {
    pub code: String,
    pub device_name: String,
    pub expires_in_secs: u64,
}

/// An address the server's remote port shut out after too many failed signatures.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockedAddress {
    pub address: String,
    pub retry_after_secs: u64,
}

pub struct NewConnectCode {
    pub code: String,
    pub made_at: Instant,
    pub expires_in_secs: u64,
    pub copied: bool,
}

#[derive(Default)]
pub struct DevicesState {
    pub list: Option<Result<Vec<DeviceEntry>, String>>,
    pub requests: Vec<PairRequestEntry>,
    pub blocked: Vec<BlockedAddress>,
    loading: bool,
    list_revision: u64,
    pub busy: bool,
    pub feedback: Option<(String, bool)>,
    pub new_code: Option<NewConnectCode>,
    pub renaming: Option<(String, Entity<InputState>)>,
}

impl DevicesState {
    pub(crate) fn clear_loading(&mut self) {
        self.loading = false;
    }
}

/// Whether Settings lists Devices: only a remote server has other computers to manage.
pub fn devices_visible(state: &AppState) -> bool {
    crate::state::REMOTE_SERVERS_ENABLED
        && state
            .active_server
            .as_ref()
            .is_some_and(|server| server.kind == ServerKind::Remote)
}

pub fn parse_devices(value: &Value) -> Result<Vec<DeviceEntry>, String> {
    let mut devices: Vec<DeviceEntry> = value
        .get("devices")
        .cloned()
        .and_then(|list| serde_json::from_value(list).ok())
        .ok_or_else(|| "The server sent an unexpected device list.".to_owned())?;
    // The server retains revoked keys to prevent re-registration.
    devices.retain(|device| device.revoked_at.is_none());
    devices.sort_by_key(|device| !device.current);
    Ok(devices)
}

pub fn parse_blocked(value: &Value) -> Vec<BlockedAddress> {
    value
        .get("blockedAddresses")
        .cloned()
        .and_then(|list| serde_json::from_value(list).ok())
        .unwrap_or_default()
}

pub fn parse_pair_requests(value: &Value) -> Vec<PairRequestEntry> {
    value
        .get("requests")
        .cloned()
        .and_then(|list| serde_json::from_value(list).ok())
        .unwrap_or_default()
}

/// "Last used 5 min ago" or "Not used yet".
pub fn device_detail(device: &DeviceEntry, now_secs: i64) -> String {
    let Some(seen) = device.last_seen_at else {
        return "Not used yet".to_owned();
    };
    let secs = (now_secs - seen).max(0);
    match secs {
        0..120 => "Last used just now".to_owned(),
        120..3_600 => format!("Last used {} min ago", secs / 60),
        3_600..86_400 => format!("Last used {} h ago", secs / 3_600),
        86_400..172_800 => "Last used yesterday".to_owned(),
        _ => format!("Last used {} days ago", secs / 86_400),
    }
}

fn now_secs() -> i64 {
    chrono::Utc::now().timestamp()
}

impl SettingsView {
    pub(crate) fn refresh_devices(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        if self.devices.loading {
            return;
        }
        self.devices.loading = true;
        let revision = self.devices.list_revision;
        let generation = self.last_connection_generation;
        self.spawn_api(
            cx,
            async move {
                tokio::join!(
                    api.get_json("/api/devices"),
                    api.get_json("/api/pair/requests")
                )
            },
            move |view, (devices, requests), cx| {
                if generation != view.last_connection_generation
                    || revision != view.devices.list_revision
                {
                    return;
                }
                view.devices.loading = false;
                let prev_list = view.devices.list.take();
                let next_list = devices
                    .as_ref()
                    .map_err(|err| err.message.clone())
                    .and_then(parse_devices);
                view.devices.list = crate::models::keep_loaded(prev_list, next_list);
                let cached_devices = devices.ok();
                if let Some(ref value) = cached_devices {
                    view.devices.blocked = parse_blocked(value);
                }
                let cached_requests = requests.ok();
                if let Some(ref value) = cached_requests {
                    view.devices.requests = parse_pair_requests(value);
                }
                if cached_devices.is_some() || cached_requests.is_some() {
                    view.persist_settings_cache(cx, |entry| {
                        if let Some(val) = cached_devices {
                            entry.devices = Some(val);
                        }
                        if let Some(val) = cached_requests {
                            entry.pair_requests = Some(val);
                        }
                    });
                }
            },
        );
    }

    /// Re-reads devices and pairing requests every [`DEVICES_REFRESH`] while Settings is open,
    /// so a pairing code shows up (and counts on the Server row) without a manual refresh.
    pub(crate) fn start_devices_refresh(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(DEVICES_REFRESH).await;
                let alive = this.update(cx, |view, cx| {
                    let state = view.app_state.read(cx);
                    let visible = state.server_status.is_ready()
                        && state.active_section == NavSection::Settings
                        && devices_visible(state);
                    if visible {
                        view.refresh_devices(cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Runs one device change, then re-reads the list.
    fn device_action(
        &mut self,
        cx: &mut Context<Self>,
        method: Method,
        path: String,
        body: Value,
        done: &'static str,
    ) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        if self.devices.busy {
            return;
        }
        self.devices.busy = true;
        self.devices.feedback = None;
        let generation = self.last_connection_generation;
        self.spawn_api(
            cx,
            async move { api.send_json::<Value>(method, &path, Some(&body)).await },
            move |view, result, cx| {
                if generation != view.last_connection_generation {
                    return;
                }
                view.devices.busy = false;
                view.devices.feedback = Some(match result {
                    Ok(response) => {
                        // A poll started before the change must not restore the old list.
                        view.devices.list_revision = view.devices.list_revision.wrapping_add(1);
                        view.devices.loading = false;
                        if let Ok(device) = serde_json::from_value::<DeviceEntry>(response)
                            && device.revoked_at.is_some()
                            && let Some(Ok(list)) = &mut view.devices.list
                        {
                            list.retain(|entry| entry.id != device.id);
                        }
                        (done.to_owned(), false)
                    }
                    Err(err) => (err.message, true),
                });
                view.hide_note_later(|v| Some(&mut v.devices.feedback), cx);
                view.refresh_devices(cx);
            },
        );
    }

    pub(crate) fn make_connect_code(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        if self.devices.busy {
            return;
        }
        self.devices.busy = true;
        self.devices.feedback = None;
        let base_url = api.base_url.clone();
        self.spawn_api(
            cx,
            async move {
                api.post_json::<Value>("/api/devices/connect-codes", Some(&json!({})))
                    .await
            },
            move |view, result, _| {
                view.devices.busy = false;
                let made = result.map_err(|err| err.message).and_then(|value| {
                    let token = value
                        .get("token")
                        .and_then(Value::as_str)
                        .ok_or_else(|| "The server sent no code.".to_owned())?;
                    let (url, cert_sha256) = code_address(&base_url, &value);
                    Ok(NewConnectCode {
                        code: ConnectCode {
                            url,
                            token: token.to_owned(),
                            cert_sha256,
                        }
                        .encode(),
                        made_at: Instant::now(),
                        expires_in_secs: value
                            .get("expiresInSecs")
                            .and_then(Value::as_u64)
                            .unwrap_or(900),
                        copied: false,
                    })
                });
                match made {
                    Ok(code) => view.devices.new_code = Some(code),
                    Err(err) => view.devices.feedback = Some((err, true)),
                }
            },
        );
    }

    fn copy_connect_code(&mut self, cx: &mut Context<Self>) {
        if let Some(code) = self.devices.new_code.as_mut() {
            cx.write_to_clipboard(ClipboardItem::new_string(code.code.clone()));
            code.copied = true;
            let copied = code.code.clone();
            self.after_note_time(cx, move |view| {
                if let Some(code) = view.devices.new_code.as_mut().filter(|c| c.code == copied) {
                    code.copied = false;
                }
            });
            cx.notify();
        }
    }

    fn start_rename(
        &mut self,
        id: String,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(name));
        input.update(cx, |input, cx| input.focus(window, cx));
        cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.save_rename(cx);
            }
        })
        .detach();
        self.devices.renaming = Some((id, input));
        cx.notify();
    }

    fn save_rename(&mut self, cx: &mut Context<Self>) {
        let Some((id, input)) = self.devices.renaming.take() else {
            return;
        };
        let name = input.read(cx).value().trim().to_owned();
        if name.is_empty() {
            return;
        }
        self.device_action(
            cx,
            Method::PATCH,
            format!("/api/devices/{}", ApiClient::path_segment(&id)),
            json!({ "name": name }),
            "Computer renamed.",
        );
    }

    fn revoke_device(&mut self, id: String, cx: &mut Context<Self>) {
        self.device_action(
            cx,
            Method::POST,
            format!("/api/devices/{}/revoke", ApiClient::path_segment(&id)),
            json!({}),
            "Computer revoked. Its key stopped working.",
        );
    }

    fn answer_pairing(&mut self, code: String, approve: bool, cx: &mut Context<Self>) {
        let (path, done) = if approve {
            ("/api/pair/approve", "Pairing approved.")
        } else {
            ("/api/pair/deny", "Pairing denied.")
        };
        self.device_action(
            cx,
            Method::POST,
            path.to_owned(),
            json!({ "code": code }),
            done,
        );
    }
}

/// Settings › Server's Computers group, on a server elsewhere: codes waiting for an answer
/// first, then each desktop with a key of its own, then **Add a computer**. Addresses shut out
/// after failed sign-ins follow in Developer mode. Nothing on a server on this computer.
pub fn render_computers(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> Vec<AnyElement> {
    if !devices_visible(view.app_state.read(cx)) {
        return Vec::new();
    }
    let developer_mode = view.app_state.read(cx).developer_mode;
    let mut rows = render_requests(view, rush, cx);
    rows.extend(render_device_list(view, developer_mode, rush, cx));
    if let Some((message, is_error)) = view.devices.feedback.as_ref() {
        rows.push(
            div()
                .py_3()
                .child(inline_feedback(message, *is_error, rush))
                .into_any_element(),
        );
    }
    rows.push(render_add_computer(view, rush, cx));
    let mut groups =
        vec![settings_group(Some("Computers"), None, None, rows, rush).into_any_element()];
    // Addresses shut out after failed sign-ins are an operator's detail (Developer mode).
    if developer_mode && !view.devices.blocked.is_empty() {
        groups.push(render_blocked(&view.devices.blocked, rush));
    }
    groups
}

fn note(text: &str, rush: &RushTheme) -> AnyElement {
    crate::theme::note(text.to_owned(), rush)
        .py_3()
        .into_any_element()
}

/// A computer's mark at the start of its row, where other groups put a logo.
fn computer_mark(rush: &RushTheme) -> AnyElement {
    div()
        .size(px(20.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .child(
            Icon::new(KitIcon::Laptop)
                .size(crate::theme::ICON_LG)
                .text_color(rush.icon),
        )
        .into_any_element()
}

/// A pairing code waiting for an answer: which computer asks, its code and how long it waits.
fn render_requests(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> Vec<AnyElement> {
    let busy = view.devices.busy;
    view.devices
        .requests
        .iter()
        .enumerate()
        .map(|(idx, request)| {
            let approve_code = request.code.clone();
            let deny_code = request.code.clone();
            let left = format!("{} min left", request.expires_in_secs.div_ceil(60));
            settings_row_with_leading(
                Some(computer_mark(rush)),
                format!("{} wants to connect", request.device_name),
                Some(status_line(
                    DotTone::Live,
                    format!("Code {}", request.code),
                    Some(&left),
                    false,
                    rush,
                )),
                None,
                [
                    ghost_button(("pair-deny", idx))
                        .label("Deny")
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.answer_pairing(deny_code.clone(), false, cx);
                        }))
                        .into_any_element(),
                    secondary_button(("pair-approve", idx))
                        .label("Approve")
                        .tooltip("Approve only a code you also see on the computer you are adding.")
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.answer_pairing(approve_code.clone(), true, cx);
                        }))
                        .into_any_element(),
                ],
                rush,
            )
            .into_any_element()
        })
        .collect()
}

fn render_device_list(
    view: &SettingsView,
    developer_mode: bool,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> Vec<AnyElement> {
    let busy = view.devices.busy;
    let now = now_secs();
    match view.devices.list.as_ref() {
        None => vec![note("Loading computers…", rush)],
        Some(Err(err)) => vec![
            div()
                .py_3()
                .child(inline_feedback(err, true, rush))
                .into_any_element(),
        ],
        Some(Ok(list)) if list.is_empty() => vec![note(
            "No desktop has a key of its own yet. This one moves to its own key when it reconnects.",
            rush,
        )],
        Some(Ok(list)) => list
            .iter()
            .enumerate()
            .map(|(idx, device)| {
                render_device_row(view, idx, device, now, busy, developer_mode, rush, cx)
            })
            .collect(),
    }
}

#[allow(clippy::too_many_arguments)]
fn render_device_row(
    view: &SettingsView,
    idx: usize,
    device: &DeviceEntry,
    now: i64,
    busy: bool,
    developer_mode: bool,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    if let Some((_, input)) = view
        .devices
        .renaming
        .as_ref()
        .filter(|(id, _)| *id == device.id)
    {
        return h_flex()
            .w_full()
            .min_h(ROW_MIN_HEIGHT)
            .py_2p5()
            .gap_3()
            .items_center()
            .child(computer_mark(rush))
            .child(
                div()
                    .flex_1()
                    .mr_1()
                    .child(field_control(Input::new(input), rush)),
            )
            .child(
                action_icon(("device-rename-cancel", idx), KitIcon::X, "Cancel").on_click(
                    cx.listener(|this, _, _, cx| {
                        this.devices.renaming = None;
                        cx.notify();
                    }),
                ),
            )
            .child(
                action_icon(("device-rename-save", idx), KitIcon::Check, "Save name")
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, _, cx| this.save_rename(cx))),
            )
            .into_any_element();
    }

    // The name alone on the first line; "This computer" leads the quieter line under it.
    let label = device.name.clone();
    let mut trailing: Vec<AnyElement> = Vec::new();
    {
        // Renaming and revoking are rare: both wait in the row's ⋯ menu. This desktop can't
        // revoke itself here: it would lose the server at once.
        let view_entity = cx.entity();
        let (id, name, current) = (device.id.clone(), device.name.clone(), device.current);
        trailing.push(
            action_icon(
                ("device-more", idx),
                KitIcon::Ellipsis,
                format!("More for {}", device.name),
            )
            .disabled(busy)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let (entity, rename_id, rename_name) =
                    (view_entity.clone(), id.clone(), name.clone());
                let mut menu = menu
                    .min_w(px(160.0))
                    .item(MenuItem::new("Rename…").on_click(move |_, window, cx| {
                        let (id, name) = (rename_id.clone(), rename_name.clone());
                        entity.update(cx, |this, cx| this.start_rename(id, name, window, cx));
                    }));
                if !current {
                    let (entity, revoke_id, revoke_name) =
                        (view_entity.clone(), id.clone(), name.clone());
                    menu = menu.item(MenuItem::new("Revoke…").destructive().on_click(
                        move |_, window, cx| {
                            entity.update(cx, |this, cx| {
                                this.devices.renaming = None;
                                cx.notify();
                            });
                            let (entity, id) = (entity.clone(), revoke_id.clone());
                            crate::theme::confirm_dialog(
                                crate::theme::Confirm {
                                    title: format!("Revoke {revoke_name}?").into(),
                                    body: "It can't reach the server until it connects again."
                                        .into(),
                                    action: "Revoke".into(),
                                    destructive: true,
                                },
                                move |_, cx| {
                                    let id = id.clone();
                                    entity.update(cx, |this, cx| this.revoke_device(id, cx));
                                },
                                window,
                                cx,
                            );
                        },
                    ));
                }
                menu
            })
            .into_any_element(),
        );
    }
    let detail = {
        let current = if device.current {
            "This computer, "
        } else {
            ""
        };
        // When it was added and its ID tell devices apart only for someone debugging pairing.
        let extra = if developer_mode {
            let suffix = device.id.strip_prefix("dev_").unwrap_or(&device.id);
            let short_id: String = suffix.chars().take(8).collect();
            let added = chrono::DateTime::from_timestamp(device.created_at, 0)
                .map(|date| date.format("%b %-d, %Y").to_string())
                .unwrap_or_else(|| "Unknown date".to_owned());
            format!(", added {added}, ID {short_id}")
        } else {
            String::new()
        };
        format!("{current}{}{extra}", device_detail(device, now))
    };
    settings_row_with_leading(
        Some(computer_mark(rush)),
        label,
        None,
        Some(detail),
        trailing,
        rush,
    )
    .into_any_element()
}

fn render_blocked(blocked: &[BlockedAddress], rush: &RushTheme) -> AnyElement {
    let rows = blocked.iter().map(|blocked| {
        settings_row(
            blocked.address.clone(),
            None,
            Some(format!(
                "{} min left",
                blocked.retry_after_secs.div_ceil(60)
            )),
            Vec::<AnyElement>::new(),
            rush,
        )
        .into_any_element()
    });
    settings_group(
        Some("Shut Out for Now"),
        None,
        Some("An address that fails to sign in 20 times in 5 minutes waits 15 minutes."),
        rows.collect::<Vec<_>>(),
        rush,
    )
    .into_any_element()
}

/// The group's last row: **Add a computer** makes a one-time code, which then takes the row's
/// place until it is used or runs out.
fn render_add_computer(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let live_code = view
        .devices
        .new_code
        .as_ref()
        .filter(|code| code.made_at.elapsed().as_secs() < code.expires_in_secs);
    let Some(code) = live_code else {
        return settings_add_row("device-code-make", "Add a Computer", rush)
            .on_click(cx.listener(|this, _, _, cx| this.make_connect_code(cx)))
            .into_any_element();
    };
    let left = code
        .expires_in_secs
        .saturating_sub(code.made_at.elapsed().as_secs())
        .div_ceil(60);
    v_flex()
        .w_full()
        .py_2p5()
        .gap_2()
        .child(
            div()
                .w_full()
                .font_family(MONO_FONT_FAMILY)
                .type_size(TYPE_MICRO)
                .text_color(rush.text)
                .child(code.code.clone()),
        )
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_subtle)
                        .child(format!(
                            "Paste it in RushDino Desktop on the other computer. Works once, {left} min left."
                        )),
                )
                .child(
                    action_icon(
                        "device-code-copy",
                        if code.copied {
                            KitIcon::Check
                        } else {
                            KitIcon::Copy
                        },
                        if code.copied { "Code copied" } else { "Copy code" },
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.copy_connect_code(cx))),
                ),
        )
        .into_any_element()
}

/// The address another computer uses, and the certificate pin that goes with it: the address
/// this desktop reaches the server at (with the pin it holds it to), unless that is this
/// computer's own; then the server's remote port as the server reports it; else none, and the
/// other desktop asks for the address.
pub(crate) fn code_address(base_url: &str, made: &Value) -> (Option<String>, Option<String>) {
    if !crate::client::profiles::is_loopback_url(base_url) {
        return (
            Some(base_url.to_owned()),
            crate::client::tls::pin_for(base_url),
        );
    }
    let remote = made.get("url").and_then(Value::as_str).map(str::to_owned);
    let pin = remote
        .as_ref()
        .and(made.get("certSha256").and_then(Value::as_str))
        .map(str::to_owned);
    (remote, pin)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_current_desktop_first_and_omits_revoked_keys() {
        let value = json!({ "devices": [
            { "id": "dev_a", "name": "Laptop", "publicKey": "k1", "createdAt": 1, "lastSeenAt": null, "revokedAt": 5, "current": false },
            { "id": "dev_b", "name": "Studio", "publicKey": "k2", "createdAt": 2, "lastSeenAt": 90, "revokedAt": null, "current": false },
            { "id": "dev_c", "name": "Laptop", "publicKey": "k3", "createdAt": 3, "lastSeenAt": 100, "revokedAt": null, "current": true }
        ]});
        let devices = parse_devices(&value).unwrap();
        let ids: Vec<&str> = devices.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids, ["dev_c", "dev_b"]);
        assert!(parse_devices(&json!({})).is_err());
        assert!(parse_blocked(&value).is_empty());
        let blocked = json!({ "devices": [], "blockedAddresses": [
            { "address": "203.0.113.9", "retryAfterSecs": 700 }
        ]});
        assert_eq!(
            parse_blocked(&blocked),
            [BlockedAddress {
                address: "203.0.113.9".to_owned(),
                retry_after_secs: 700
            }]
        );

        let requests = parse_pair_requests(&json!({ "requests": [
            { "requestId": "r1", "code": "ABC-234", "deviceName": "New Mac", "expiresInSecs": 290 }
        ]}));
        assert_eq!(requests[0].code, "ABC-234");
        assert_eq!(requests[0].expires_in_secs.div_ceil(60), 5);
        assert!(parse_pair_requests(&json!({})).is_empty());
    }

    #[test]
    fn device_detail_formats_last_used_relative_time() {
        let device = |last_seen_at| DeviceEntry {
            id: "dev_a".to_owned(),
            name: "Mac".to_owned(),
            created_at: 0,
            last_seen_at,
            revoked_at: None,
            current: false,
        };
        let now = 1_000_000;
        assert_eq!(device_detail(&device(None), now), "Not used yet");
        assert_eq!(
            device_detail(&device(Some(now - 30)), now),
            "Last used just now"
        );
        assert_eq!(
            device_detail(&device(Some(now - 600)), now),
            "Last used 10 min ago"
        );
        assert_eq!(
            device_detail(&device(Some(now - 7_200)), now),
            "Last used 2 h ago"
        );
        assert_eq!(
            device_detail(&device(Some(now - 90_000)), now),
            "Last used yesterday"
        );
        assert_eq!(
            device_detail(&device(Some(now - 400_000)), now),
            "Last used 4 days ago"
        );
    }
}
