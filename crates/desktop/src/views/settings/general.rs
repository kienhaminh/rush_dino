use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement,
    Styled, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{Disableable, IconName, Sizable as _, h_flex, input::Input, v_flex};
use serde_json::Value;

use crate::brand_logos::render_provider_logo;
use crate::fonts::MONO_FONT_FAMILY;
use crate::state::ServerStatus;
use crate::theme::{
    AppearancePreference, RADIUS_PILL, RADIUS_SM, RushTheme, TYPE_EYEBROW, TYPE_MICRO,
    TYPE_SECONDARY,
};

use super::SettingsView;
use super::components::{
    DotTone, inline_feedback, neutral_chip, page_header, primary_button, segmented_control,
    settings_group, settings_row, settings_row_with_leading, soft_button, status_line,
};

pub fn extract_port_from_url(url: &str) -> Option<u16> {
    let after_scheme = url.split("://").nth(1).unwrap_or(url);
    let host_port = after_scheme.split('/').next()?;
    let port_str = host_port.rsplit(':').next()?;
    port_str.parse::<u16>().ok()
}

pub fn render_general_section(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let state = view.app_state.read(cx);
    let appearance = state.appearance;
    let server_status = state.server_status.clone();
    let health = state.health.clone();
    let api_base_url = state.api.as_ref().map(|a| a.base_url.clone());

    let app_for_appearance = view.app_state.clone();
    let appearance_group = settings_group(
        Some("Appearance"),
        None,
        None,
        [settings_row(
            "Theme",
            None,
            Some("Follow macOS appearance, or force Light or Dark.".to_owned()),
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
        .into_any_element()],
        rush,
    );

    // Local Server group
    let (srv_tone, srv_label, srv_detail) = match &server_status {
        ServerStatus::Ready(_) => (DotTone::Ok, "Ready", None),
        ServerStatus::Starting => (DotTone::Live, "Starting", None),
        ServerStatus::Error(err) => (DotTone::Bad, "Error", Some(err.as_str())),
        ServerStatus::Stopped => (DotTone::Idle, "Stopped", None),
    };

    let config_host = view
        .config
        .as_ref()
        .and_then(|c| c.get("host").and_then(Value::as_str));
    let config_port = view
        .config
        .as_ref()
        .and_then(|c| c.get("port").and_then(Value::as_u64))
        .map(|p| p as u16);

    let base_url_display: Option<String> = api_base_url.clone().or_else(|| {
        match (config_host, config_port) {
            (Some(h), Some(p)) => Some(format!("http://{h}:{p}")),
            _ if !server_status.is_ready() => Some("Not connected".to_owned()),
            _ => None,
        }
    });

    let active_port = api_base_url
        .as_deref()
        .and_then(extract_port_from_url)
        .or(config_port);

    let chat_ready_label = match health.as_ref().and_then(|h| h.chat_ready) {
        Some(true) => "Ready",
        Some(false) => "Setup needed",
        None => "Unknown",
    };

    let mut health_chips: Vec<AnyElement> = vec![neutral_chip(
        format!("chatReady: {chat_ready_label}"),
        true,
        rush,
    )];
    if let Some(version) = health.as_ref().and_then(|h| h.version.as_deref()) {
        health_chips.push(neutral_chip(format!("v{version}"), true, rush));
    }
    if let Some(port) = active_port {
        health_chips.push(neutral_chip(format!("port {port}"), true, rush));
    }
    if let Some(provider) = health.as_ref().and_then(|h| h.provider.as_deref()) {
        health_chips.push(neutral_chip(format!("provider: {provider}"), true, rush));
    }
    if let Some(sandbox) = health.as_ref().and_then(|h| h.shell_sandbox) {
        health_chips.push(neutral_chip(
            if sandbox { "sandbox: on" } else { "sandbox: off" },
            true,
            rush,
        ));
    }

    let reconnect_btn = soft_button("settings-server-reconnect", cx, rush)
        .icon(IconName::RefreshCw)
        .label("Reconnect / Restart")
        .on_click(cx.listener(|this, _, _, cx| {
            this.app_state.update(cx, |s, cx| s.retry_connect(cx));
        }));

    let open_web_btn = soft_button("settings-open-web", cx, rush)
        .icon(IconName::ExternalLink)
        .label("Open Full Web App")
        .disabled(!server_status.is_ready())
        .on_click(cx.listener(|this, _, _, cx| {
            this.app_state
                .update(cx, |s, cx| s.open_web_workspace("/", cx));
        }));

    let mut server_rows = vec![
        settings_row(
            "Connection",
            Some(status_line(
                srv_tone,
                if server_status.is_ready() {
                    "Connected"
                } else {
                    srv_label
                },
                base_url_display.as_deref(),
                true,
                rush,
            )),
            srv_detail.map(str::to_owned),
            [reconnect_btn.into_any_element(), open_web_btn.into_any_element()],
            rush,
        )
        .into_any_element(),
        h_flex()
            .w_full()
            .py_2p5()
            .border_t_1()
            .border_color(rush.hair)
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .text_size(TYPE_SECONDARY)
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(rush.text)
                    .child("Health details"),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .justify_end()
                    .gap_1p5()
                    .children(health_chips),
            )
            .into_any_element(),
    ];

    if let Some(err) = health
        .as_ref()
        .and_then(|h| h.runtime_unavailable_error.as_deref())
        .filter(|e| !e.trim().is_empty())
    {
        server_rows.push(
            div()
                .pb_2()
                .text_size(TYPE_MICRO)
                .text_color(rush.danger)
                .child(err.to_owned())
                .into_any_element(),
        );
    }

    let server_group = settings_group(Some("Local server"), None, None, server_rows, rush);

    // Coding Agent CLIs group from GET /api/system/capabilities
    let refresh_caps_btn = soft_button("settings-refresh-clis", cx, rush)
        .icon(IconName::RefreshCw)
        .label("Refresh")
        .on_click(cx.listener(|this, _, _, cx| {
            this.app_state
                .update(cx, |s, cx| s.refresh_capabilities(cx));
        }));

    let clis_rows: Vec<AnyElement> = match state.capabilities.as_ref() {
        None => vec![
            settings_row(
                "Detected CLIs",
                None,
                Some("Checking local coding agent binaries (codex, claude, agy, opencode)…".to_owned()),
                [refresh_caps_btn.into_any_element()],
                rush,
            )
            .into_any_element(),
        ],
        Some(caps) if caps.local_clis.is_empty() => vec![
            settings_row(
                "Detected CLIs",
                None,
                Some("No coding agent CLIs detected on PATH.".to_owned()),
                [refresh_caps_btn.into_any_element()],
                rush,
            )
            .into_any_element(),
        ],
        Some(caps) => {
            let mut rows = vec![
                h_flex()
                    .w_full()
                    .py_2()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(TYPE_MICRO)
                            .text_color(rush.text_subtle)
                            .child("Local coding agent CLIs discovered on this Mac"),
                    )
                    .child(refresh_caps_btn)
                    .into_any_element(),
            ];
            for cli in &caps.local_clis {
                let path_or_hint = cli
                    .path
                    .clone()
                    .or_else(|| (!cli.usage_hint.trim().is_empty()).then(|| cli.usage_hint.clone()))
                    .unwrap_or_else(|| "Not found on PATH".to_owned());
                let cap_badges: Vec<AnyElement> = cli
                    .capabilities
                    .iter()
                    .take(3)
                    .map(|cap| neutral_chip(cap.clone(), true, rush))
                    .collect();

                let status_badge = super::components::pill_badge(
                    if cli.available {
                        "Available"
                    } else {
                        "Not installed"
                    },
                    if cli.available {
                        rush.success
                    } else {
                        rush.text_muted
                    },
                    if cli.available {
                        rush.success_surface
                    } else {
                        rush.fill
                    },
                    Some(if cli.available {
                        rush.success_fill
                    } else {
                        rush.icon
                    }),
                );

                rows.push(
                    div()
                        .border_t_1()
                        .border_color(rush.hair)
                        .child(settings_row_with_leading(
                            render_provider_logo(&cli.id, 20.0, cx),
                            cli.binary.clone(),
                            Some(status_line(
                                if cli.available {
                                    DotTone::Ok
                                } else {
                                    DotTone::Idle
                                },
                                if cli.available { "Ready" } else { "Missing" },
                                Some(path_or_hint.as_str()),
                                true,
                                rush,
                            )),
                            None,
                            cap_badges.into_iter().chain([status_badge]),
                            rush,
                        ))
                        .into_any_element(),
                );
            }
            rows
        }
    };

    let clis_group = settings_group(Some("Coding Agent CLIs"), None, None, clis_rows, rush);

    // Default Model & Config group
    let config_group = render_default_model_group(view, rush, cx);

    v_flex()
        .w_full()
        .gap_6()
        .child(page_header(
            "General",
            "Workspace connection, coding agent CLIs, and appearance.",
            rush,
        ))
        .child(server_group)
        .child(clis_group)
        .child(appearance_group)
        .child(config_group)
        .into_any_element()
}

fn render_default_model_group(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> gpui::Div {
    let current_choice = view
        .config
        .as_ref()
        .and_then(|c| c.get("chat_model_choice"))
        .filter(|v| !v.is_null());

    let active_summary = current_choice
        .map(|choice| {
            let pid = choice
                .get("profile_id")
                .and_then(Value::as_str)
                .unwrap_or("—");
            let model = choice.get("model").and_then(Value::as_str).unwrap_or("—");
            let profile_name = view
                .profiles
                .iter()
                .find(|p| p.id == pid)
                .map(|p| p.name.as_str())
                .unwrap_or(pid);
            format!("{profile_name} · {model}")
        })
        .unwrap_or_else(|| "Not set".to_owned());

    let mut rows: Vec<AnyElement> = Vec::new();

    // Active provider profile picker pills
    let profile_pills: AnyElement = if view.profiles.is_empty() {
        div()
            .text_size(TYPE_MICRO)
            .text_color(rush.text_subtle)
            .child("No profiles configured yet — add one in Providers & Models.")
            .into_any_element()
    } else {
        h_flex()
            .flex_wrap()
            .gap_1p5()
            .children(view.profiles.iter().enumerate().map(|(idx, profile)| {
                let selected = view.selected_default_profile_id.as_deref() == Some(&profile.id);
                let pid = profile.id.clone();
                let default_model = profile.default_model.clone();
                let kind = profile.provider_kind.clone();
                h_flex()
                    .id(("general-profile-pill", idx))
                    .items_center()
                    .gap_1p5()
                    .px_2p5()
                    .h(px(26.0))
                    .rounded(RADIUS_PILL)
                    .cursor_pointer()
                    .bg(if selected { rush.selection } else { rush.fill })
                    .when(selected, |this| this.border_1().border_color(rush.hair2))
                    .hover(|s| s.bg(rush.selection))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.selected_default_profile_id = Some(pid.clone());
                        if this.default_model_input.read(cx).value().trim().is_empty() {
                            let model = if !default_model.trim().is_empty() {
                                default_model.clone()
                            } else {
                                this.fallback_model_for(&kind)
                            };
                            this.default_model_input.update(cx, |input, cx| {
                                input.set_value(model, window, cx);
                            });
                        }
                        cx.notify();
                    }))
                    .when(selected, |this| {
                        this.child(div().size(px(6.0)).rounded(RADIUS_PILL).bg(rush.accent))
                    })
                    .child(
                        div()
                            .text_size(TYPE_MICRO)
                            .font_weight(if selected {
                                gpui::FontWeight::MEDIUM
                            } else {
                                gpui::FontWeight::NORMAL
                            })
                            .text_color(if selected {
                                rush.text
                            } else {
                                rush.text_muted
                            })
                            .child(format!("{} ({})", profile.name, profile.provider_title())),
                    )
            }))
            .into_any_element()
    };

    rows.push(
        v_flex()
            .w_full()
            .py_2p5()
            .gap_2()
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .text_size(TYPE_SECONDARY)
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rush.text)
                            .child("Default provider"),
                    )
                    .child(
                        div()
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(TYPE_MICRO)
                            .text_color(rush.text_subtle)
                            .child(active_summary),
                    ),
            )
            .child(profile_pills)
            .into_any_element(),
    );

    let save_btn = primary_button("settings-save-default-model", cx, rush)
        .label(if view.saving_config {
            "Saving…"
        } else {
            "Save defaults"
        })
        .disabled(view.saving_config || !view.app_state.read(cx).server_status.is_ready())
        .on_click(cx.listener(|this, _, _, cx| {
            this.save_default_model(cx);
        }));

    rows.push(
        v_flex()
            .w_full()
            .py_2p5()
            .gap_2()
            .border_t_1()
            .border_color(rush.hair)
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .w(px(120.0))
                            .text_size(TYPE_SECONDARY)
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rush.text)
                            .child("Default model"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&view.default_model_input).small()),
                    )
                    .child(save_btn),
            )
            .when_some(view.config_feedback.as_ref(), |this, (msg, is_err)| {
                this.child(inline_feedback(msg, *is_err, rush))
            })
            .into_any_element(),
    );

    // Config summary rows from GET /api/config
    if let Some(cfg) = view.config.as_ref() {
        let log_level = cfg
            .get("log_level")
            .and_then(Value::as_str)
            .unwrap_or("—")
            .to_owned();
        let data_dir = cfg
            .get("data_dir")
            .and_then(Value::as_str)
            .unwrap_or("—")
            .to_owned();
        let permission_policy = cfg
            .pointer("/security/permission_policy")
            .and_then(Value::as_str)
            .unwrap_or("—")
            .to_owned();
        let thinking = cfg
            .pointer("/agent/thinking_level")
            .and_then(Value::as_str)
            .unwrap_or("default")
            .to_owned();
        let max_ctx = cfg
            .pointer("/agent/max_context_tokens")
            .and_then(Value::as_u64)
            .map(|n| n.to_string())
            .unwrap_or_else(|| "default".to_owned());

        let summary_items = [
            ("Log level", log_level),
            ("Permission policy", permission_policy),
            ("Thinking level", thinking),
            ("Max context tokens", max_ctx),
            ("Data directory", data_dir),
        ];

        let mut summary_grid = v_flex()
            .w_full()
            .pt_2p5()
            .pb_1()
            .gap_1p5()
            .border_t_1()
            .border_color(rush.hair);

        for (label, val) in summary_items {
            summary_grid = summary_grid.child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .py_0p5()
                    .child(
                        div()
                            .text_size(TYPE_MICRO)
                            .text_color(rush.text_subtle)
                            .child(label),
                    )
                    .child(
                        div()
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(TYPE_EYEBROW)
                            .text_color(rush.text_muted)
                            .rounded(RADIUS_SM)
                            .child(val),
                    ),
            );
        }
        rows.push(summary_grid.into_any_element());
    } else {
        rows.push(
            div()
                .py_2()
                .border_t_1()
                .border_color(rush.hair)
                .text_size(TYPE_MICRO)
                .text_color(rush.text_subtle)
                .child(if view.loading_data {
                    "Loading server configuration…"
                } else {
                    "Server configuration unavailable."
                })
                .into_any_element(),
        );
    }

    settings_group(
        Some("Default Model & Config"),
        None,
        Some("Reads and updates `/api/config` (`chat_model_choice`)."),
        rows,
        rush,
    )
}
