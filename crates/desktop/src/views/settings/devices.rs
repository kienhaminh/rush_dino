//! Settings › Devices, shown while connected to a remote server: the desktops that hold a key
//! of their own (`GET /api/devices`), pairing codes waiting for approval (`GET
//! /api/pair/requests`), and one-time connect codes for another computer.

use std::time::{Duration, Instant};

use gpui::{
    AnyElement, AppContext as _, ClipboardItem, Context, Entity, IntoElement, ParentElement,
    Styled, Window, div,
};
use gpui_component::{
    Disableable as _, h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;
use reqwest::Method;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::client::{ApiClient, ServerKind, connect_code::ConnectCode};
use crate::fonts::MONO_FONT_FAMILY;
use crate::state::{AppState, NavSection, SettingsSectionKind};
use crate::theme::{
    RushTheme, TYPE_MICRO, action_icon, destructive_button, field_control_sm, ghost_button,
};

use super::SettingsView;
use super::components::{
    GROUP_GAP, ROW_MIN_HEIGHT, inline_feedback, page_header, settings_group, settings_row,
    soft_button,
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
    pub confirm_revoke: Option<String>,
}

/// Whether Settings lists Devices: only a remote server has other computers to manage.
pub fn devices_visible(state: &AppState) -> bool {
    state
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
            move |view, (devices, requests), _| {
                if generation != view.last_connection_generation
                    || revision != view.devices.list_revision
                {
                    return;
                }
                view.devices.loading = false;
                view.devices.blocked = devices.as_ref().map(parse_blocked).unwrap_or_default();
                view.devices.list = Some(
                    devices
                        .map_err(|err| err.message)
                        .and_then(|value| parse_devices(&value)),
                );
                view.devices.requests = requests
                    .map(|value| parse_pair_requests(&value))
                    .unwrap_or_default();
            },
        );
    }

    /// Re-reads devices and pairing requests every [`DEVICES_REFRESH`] while Devices is open,
    /// so a pairing code shows up without a manual refresh.
    pub(crate) fn start_devices_refresh(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(DEVICES_REFRESH).await;
                let alive = this.update(cx, |view, cx| {
                    let state = view.app_state.read(cx);
                    let visible = state.server_status.is_ready()
                        && state.active_section == NavSection::Settings
                        && state.active_settings_section == SettingsSectionKind::Devices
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
        self.devices.confirm_revoke = None;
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
            "Device renamed.",
        );
    }

    fn revoke_device(&mut self, id: String, cx: &mut Context<Self>) {
        self.devices.confirm_revoke = None;
        self.device_action(
            cx,
            Method::POST,
            format!("/api/devices/{}/revoke", ApiClient::path_segment(&id)),
            json!({}),
            "Device revoked. Its key stopped working.",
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

pub fn render_devices_section(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let mut root = v_flex()
        .w_full()
        .gap(GROUP_GAP)
        .child(page_header("Devices", rush));

    if !devices_visible(view.app_state.read(cx)) {
        return root
            .child(note(
                "Connect to a remote server to manage paired devices.",
                rush,
            ))
            .into_any_element();
    }

    if let Some((message, is_error)) = view.devices.feedback.as_ref() {
        root = root.child(inline_feedback(message, *is_error, rush));
    }
    if !view.devices.requests.is_empty() {
        root = root.child(render_requests(view, rush, cx));
    }
    root = root.child(render_device_list(view, rush, cx));
    // Addresses shut out after failed sign-ins are an operator's detail (Developer mode).
    if view.app_state.read(cx).developer_mode && !view.devices.blocked.is_empty() {
        root = root.child(render_blocked(&view.devices.blocked, rush));
    }
    root = root.child(render_add_device(view, rush, cx));
    root.into_any_element()
}

fn note(text: &str, rush: &RushTheme) -> AnyElement {
    div()
        .py_4()
        .text_size(TYPE_MICRO)
        .text_color(rush.text_muted)
        .child(text.to_owned())
        .into_any_element()
}

fn render_requests(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let busy = view.devices.busy;
    let rows = view
        .devices
        .requests
        .iter()
        .enumerate()
        .map(|(idx, request)| {
            let approve_code = request.code.clone();
            let deny_code = request.code.clone();
            settings_row(
                request.device_name.clone(),
                None,
                Some(format!(
                    "Code {} · {} min left",
                    request.code,
                    request.expires_in_secs.div_ceil(60)
                )),
                [
                    ghost_button(("pair-deny", idx))
                        .label("Deny")
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.answer_pairing(deny_code.clone(), false, cx);
                        }))
                        .into_any_element(),
                    soft_button(("pair-approve", idx), cx, rush)
                        .label("Approve")
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.answer_pairing(approve_code.clone(), true, cx);
                        }))
                        .into_any_element(),
                ],
                rush,
            )
            .into_any_element()
        });
    settings_group(
        Some("Waiting for approval"),
        None,
        Some("Approve only a code you see on the computer you are adding."),
        rows.collect::<Vec<_>>(),
        rush,
    )
    .into_any_element()
}

fn render_device_list(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let busy = view.devices.busy;
    let now = now_secs();
    let rows: Vec<AnyElement> = match view.devices.list.as_ref() {
        None => vec![note("Loading devices…", rush)],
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
            .map(|(idx, device)| render_device_row(view, idx, device, now, busy, rush, cx))
            .collect(),
    };
    settings_group(
        Some("Devices"),
        None,
        Some("Revoking a device stops its key at once. The rushdino CLI on the server keeps its own access."),
        rows,
        rush,
    )
    .into_any_element()
}

fn render_device_row(
    view: &SettingsView,
    idx: usize,
    device: &DeviceEntry,
    now: i64,
    busy: bool,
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
            .gap_1()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .mr_1()
                    .child(field_control_sm(Input::new(input))),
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

    // The name alone on the first line; "This device" leads the quieter line under it.
    let label = device.name.clone();
    let mut trailing: Vec<AnyElement> = Vec::new();
    let confirming = view.devices.confirm_revoke.as_deref() == Some(device.id.as_str());
    if confirming {
        let id = device.id.clone();
        trailing.push(
            ghost_button(("device-revoke-cancel", idx))
                .label("Cancel")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.devices.confirm_revoke = None;
                    cx.notify();
                }))
                .into_any_element(),
        );
        trailing.push(
            destructive_button(("device-revoke-confirm", idx))
                .label("Revoke device")
                .disabled(busy)
                .on_click(cx.listener(move |this, _, _, cx| this.revoke_device(id.clone(), cx)))
                .into_any_element(),
        );
    } else {
        let (id, name) = (device.id.clone(), device.name.clone());
        trailing.push(
            action_icon(("device-rename", idx), KitIcon::Pencil, "Rename device")
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.start_rename(id.clone(), name.clone(), window, cx);
                }))
                .into_any_element(),
        );
        // This desktop can't revoke itself here: it would lose the server at once.
        if !device.current {
            let id = device.id.clone();
            trailing.push(
                action_icon(("device-revoke", idx), KitIcon::Trash, "Revoke device")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.devices.renaming = None;
                        this.devices.confirm_revoke = Some(id.clone());
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
    }
    let detail = if confirming {
        Some("Revoke? This computer can't reach the server until it connects again.".to_owned())
    } else {
        let current = if device.current {
            "This device · "
        } else {
            ""
        };
        // When it was added and its ID tell devices apart only for someone debugging pairing.
        let extra = if view.app_state.read(cx).developer_mode {
            let suffix = device.id.strip_prefix("dev_").unwrap_or(&device.id);
            let short_id: String = suffix.chars().take(8).collect();
            let added = chrono::DateTime::from_timestamp(device.created_at, 0)
                .map(|date| date.format("%b %-d, %Y").to_string())
                .unwrap_or_else(|| "Unknown date".to_owned());
            format!(" · Added {added} · ID {short_id}")
        } else {
            String::new()
        };
        Some(format!("{current}{}{extra}", device_detail(device, now)))
    };
    settings_row(label, None, detail, trailing, rush).into_any_element()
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
        Some("Shut out for now"),
        None,
        Some("An address that fails to sign in 20 times in 5 minutes waits 15 minutes."),
        rows.collect::<Vec<_>>(),
        rush,
    )
    .into_any_element()
}

fn render_add_device(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let busy = view.devices.busy;
    let live_code = view
        .devices
        .new_code
        .as_ref()
        .filter(|code| code.made_at.elapsed().as_secs() < code.expires_in_secs);
    let row = match live_code {
        Some(code) => {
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
                        .text_size(TYPE_MICRO)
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
                                .text_size(TYPE_MICRO)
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
        None => settings_row(
            "Connect code",
            None,
            Some("A one-time code for another computer, valid 15 minutes.".to_owned()),
            [soft_button("device-code-make", cx, rush)
                .label("Make code")
                .disabled(busy)
                .on_click(cx.listener(|this, _, _, cx| this.make_connect_code(cx)))
                .into_any_element()],
            rush,
        )
        .into_any_element(),
    };
    settings_group(Some("Add a computer"), None, None, [row], rush).into_any_element()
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
    fn says_when_a_device_was_last_used() {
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
