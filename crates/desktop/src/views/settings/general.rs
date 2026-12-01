use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{Disableable, Sizable as _, h_flex, input::Input, switch::Switch, v_flex};
use serde_json::Value;

use crate::brand_logos::render_provider_logo;
use crate::client::ServerKind;
use crate::fonts::MONO_FONT_FAMILY;
use crate::models::ProviderKind;
use crate::state::ServerStatus;
use crate::theme::{
    AppearancePreference, RADIUS_PILL, RushTheme, TYPE_MICRO, TYPE_SECONDARY, field_control, kv_row,
};

use super::SettingsView;
use super::connectors::render_connectors_group;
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

/// Readable provider name for a raw provider id reported by `/health`.
fn provider_display_name(raw: &str) -> String {
    match raw {
        "anthropic" => ProviderKind::Anthropic.title().to_owned(),
        "openai" => ProviderKind::OpenAI.title().to_owned(),
        "openrouter" => ProviderKind::OpenRouter.title().to_owned(),
        "opencode" => ProviderKind::OpenCode.title().to_owned(),
        "vercel" => ProviderKind::Vercel.title().to_owned(),
        other => other.to_owned(),
    }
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
    let active_server = state.active_server.clone();
    let api_base_url = state.api.as_ref().map(|a| a.base_url.clone());

    let app_for_appearance = view.app_state.clone();
    let appearance_group = settings_group(
        Some("Appearance"),
        None,
        None,
        [settings_row(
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
        .into_any_element()],
        rush,
    );

    // Server group
    let (srv_tone, srv_label, srv_detail) = match &server_status {
        ServerStatus::Ready(_) => (DotTone::Ok, "Connected", None),
        ServerStatus::Starting => (DotTone::Live, "Connecting", None),
        ServerStatus::Error(err) => (DotTone::Bad, "Error", Some(err.as_str())),
        ServerStatus::Stopped => (DotTone::Idle, "Stopped", None),
        ServerStatus::Unconfigured => (DotTone::Idle, "Not connected", None),
    };

    let server_mode_label = match active_server.as_ref() {
        Some(info) => match (info.kind, info.from_env) {
            (ServerKind::Remote, true) => Some(format!("{} · Remote (env)", info.name)),
            (ServerKind::Remote, false) => Some(format!("{} · Tailscale", info.name)),
            (ServerKind::Local, true) => Some(format!("{} · Local (env)", info.name)),
            (ServerKind::Local, false) => Some(format!("{} · Local", info.name)),
        },
        None if matches!(server_status, ServerStatus::Unconfigured) => {
            Some("Not configured".to_owned())
        }
        None => None,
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

    let base_url_display: Option<String> =
        api_base_url
            .clone()
            .or_else(|| match (config_host, config_port) {
                (Some(h), Some(p)) => Some(format!("http://{h}:{p}")),
                _ if !server_status.is_ready() => Some("Not connected".to_owned()),
                _ => None,
            });

    let active_port = api_base_url
        .as_deref()
        .and_then(extract_port_from_url)
        .or(config_port);

    let (chat_tone, chat_label) = match health.as_ref().and_then(|h| h.chat_ready) {
        Some(true) => (DotTone::Ok, "Chat ready"),
        Some(false) => (DotTone::Idle, "Chat needs setup"),
        None => (DotTone::Idle, "Chat status unknown"),
    };

    let mut health_parts: Vec<String> = Vec::new();
    if let Some(version) = health.as_ref().and_then(|h| h.version.as_deref()) {
        health_parts.push(format!("Version {version}"));
    }
    if let Some(port) = active_port {
        health_parts.push(format!("Port {port}"));
    }
    if let Some(provider) = health.as_ref().and_then(|h| h.provider.as_deref()) {
        health_parts.push(format!("Provider {}", provider_display_name(provider)));
    }
    if let Some(sandbox) = health.as_ref().and_then(|h| h.shell_sandbox) {
        health_parts.push(if sandbox { "Sandbox on" } else { "Sandbox off" }.to_owned());
    }

    let switch_server_btn = soft_button("settings-server-switch", cx, rush)
        .label("Switch server")
        .on_click(cx.listener(|this, _, _, cx| {
            this.app_state.update(cx, |s, cx| s.open_server_connect(cx));
        }));

    let reconnect_btn = soft_button("settings-server-reconnect", cx, rush)
        .label("Reconnect")
        .on_click(cx.listener(|this, _, _, cx| {
            this.app_state.update(cx, |s, cx| s.retry_connect(cx));
        }));

    let connection_detail = match (server_mode_label, srv_detail) {
        (Some(mode), Some(err)) => Some(format!("{mode} · {err}")),
        (Some(mode), None) => Some(mode),
        (None, Some(err)) => Some(err.to_owned()),
        (None, None) => None,
    };

    let mut server_rows = vec![
        settings_row(
            "Connection",
            Some(status_line(
                srv_tone,
                srv_label,
                base_url_display.as_deref(),
                true,
                rush,
            )),
            connection_detail,
            [
                switch_server_btn.into_any_element(),
                reconnect_btn.into_any_element(),
            ],
            rush,
        )
        .into_any_element(),
        settings_row(
            "Health",
            Some(status_line(chat_tone, chat_label, None, false, rush)),
            Some(health_parts.join(" · ")),
            std::iter::empty::<AnyElement>(),
            rush,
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
                .py_3()
                .child(inline_feedback(err, true, rush))
                .into_any_element(),
        );
    }

    let server_group = settings_group(Some("Server"), None, None, server_rows, rush);

    let cli_host_label = if active_server
        .as_ref()
        .is_some_and(|s| s.kind == ServerKind::Remote)
    {
        "installed on server"
    } else {
        "installed on this Mac"
    };

    // Coding agent CLIs group from GET /api/system/capabilities
    let refresh_caps_btn = soft_button("settings-refresh-clis", cx, rush)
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
                Some("Checking for codex, claude, agy and opencode…".to_owned()),
                [refresh_caps_btn.into_any_element()],
                rush,
            )
            .into_any_element(),
        ],
        Some(caps) if caps.local_clis.is_empty() => vec![
            settings_row(
                "Detected CLIs",
                None,
                Some("No coding agent CLIs found on PATH.".to_owned()),
                [refresh_caps_btn.into_any_element()],
                rush,
            )
            .into_any_element(),
        ],
        Some(caps) => {
            let available = caps.local_clis.iter().filter(|c| c.available).count();
            let mut rows = vec![
                settings_row(
                    "Detected CLIs",
                    None,
                    Some(format!(
                        "{available} of {} {cli_host_label}",
                        caps.local_clis.len()
                    )),
                    [refresh_caps_btn.into_any_element()],
                    rush,
                )
                .into_any_element(),
            ];
            for cli in &caps.local_clis {
                // A missing CLI has no path; its status label already says so.
                let path_or_hint = cli.path.clone().or_else(|| {
                    (cli.available && !cli.usage_hint.trim().is_empty())
                        .then(|| cli.usage_hint.clone())
                });
                let capabilities: Vec<&str> = cli
                    .capabilities
                    .iter()
                    .take(3)
                    .map(String::as_str)
                    .collect();
                let trailing: Vec<AnyElement> = if capabilities.is_empty() {
                    Vec::new()
                } else {
                    vec![neutral_chip(capabilities.join(" · "), false, rush)]
                };

                rows.push(
                    settings_row_with_leading(
                        render_provider_logo(&cli.id, 20.0, cx),
                        cli.binary.clone(),
                        Some(status_line(
                            if cli.available {
                                DotTone::Ok
                            } else {
                                DotTone::Idle
                            },
                            if cli.available {
                                "Ready"
                            } else {
                                "Not installed"
                            },
                            path_or_hint.as_deref(),
                            true,
                            rush,
                        )),
                        None,
                        trailing,
                        rush,
                    )
                    .into_any_element(),
                );
            }
            rows
        }
    };

    let clis_group = settings_group(Some("Coding agent CLIs"), None, None, clis_rows, rush);

    let developer_mode = state.developer_mode;
    let app_for_developer = view.app_state.clone();
    let developer_group = settings_group(
        Some("Developer"),
        None,
        None,
        [settings_row(
            "Developer mode",
            None,
            Some(
                "Show the read-only runtime configuration below, the detailed Metrics tabs, message traces, and the Context and Activity Monitor in the bot panel."
                    .to_owned(),
            ),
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
        .into_any_element()],
        rush,
    );

    let model_group = render_default_model_group(view, rush, cx);

    v_flex()
        .w_full()
        .gap_6()
        .child(page_header("General", rush))
        .child(server_group)
        .child(render_connectors_group(view, rush))
        .child(clis_group)
        .child(appearance_group)
        .child(developer_group)
        .child(model_group)
        // Log level, data directory and the rest are tuning details (Developer mode).
        .when(developer_mode, |this| {
            this.child(render_config_summary_group(view, rush))
        })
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

    let active_summary = current_choice.map(|choice| {
        let pid = choice.get("profile_id").and_then(Value::as_str);
        let model = choice.get("model").and_then(Value::as_str).unwrap_or("—");
        let profile_name = pid
            .and_then(|pid| view.profiles.iter().find(|p| p.id == pid))
            .map(|p| p.name.as_str())
            .unwrap_or("Unknown profile");
        format!("Current: {profile_name} · {model}")
    });

    // Default provider picker: plain chips, `fill` hover and `selection` for the chosen one.
    let profile_picker: AnyElement = if view.profiles.is_empty() {
        div()
            .text_size(TYPE_MICRO)
            .text_color(rush.text_subtle)
            .child("No provider profiles yet. Add one in Providers.")
            .into_any_element()
    } else {
        h_flex()
            .flex_wrap()
            .gap_1()
            .children(view.profiles.iter().enumerate().map(|(idx, profile)| {
                let selected = view.selected_default_profile_id.as_deref() == Some(&profile.id);
                let pid = profile.id.clone();
                let default_model = profile.default_model.clone();
                let kind = profile.provider_kind.clone();
                h_flex()
                    .id(("general-profile-pill", idx))
                    .items_center()
                    .px_2p5()
                    .h(px(24.0))
                    .rounded(RADIUS_PILL)
                    .cursor_pointer()
                    .text_size(TYPE_MICRO)
                    .when(selected, |this| {
                        this.bg(rush.selection).text_color(rush.text)
                    })
                    .when(!selected, |this| {
                        this.text_color(rush.text_muted)
                            .hover(|s| s.bg(rush.fill).text_color(rush.text))
                    })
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
                    .child(format!("{} ({})", profile.name, profile.provider_title()))
            }))
            .into_any_element()
    };

    let save_btn = primary_button("settings-save-default-model", cx, rush)
        .label(if view.saving_config {
            "Saving…"
        } else {
            "Save model"
        })
        .disabled(view.saving_config || !view.app_state.read(cx).server_status.is_ready())
        .on_click(cx.listener(|this, _, _, cx| {
            this.save_default_model(cx);
        }));

    let rows: Vec<AnyElement> = vec![
        v_flex()
            .w_full()
            .pb_3()
            .child(settings_row(
                "Provider",
                None,
                active_summary,
                std::iter::empty::<AnyElement>(),
                rush,
            ))
            .child(profile_picker)
            .into_any_element(),
        v_flex()
            .w_full()
            .py_2p5()
            .gap_2()
            .child(
                h_flex()
                    .w_full()
                    .min_h(px(32.0))
                    .items_center()
                    .gap_4()
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(TYPE_SECONDARY)
                            .line_height(px(18.0))
                            .text_color(rush.text)
                            .child("Model"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(field_control(Input::new(&view.default_model_input))),
                    )
                    .child(save_btn),
            )
            .when_some(view.config_feedback.as_ref(), |this, (msg, is_err)| {
                this.child(inline_feedback(msg, *is_err, rush))
            })
            .into_any_element(),
    ];

    settings_group(Some("Default model"), None, None, rows, rush)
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
        let permission_policy = super::security::policy_from_config(cfg)
            .map(|p| p.label().to_owned())
            .unwrap_or_else(|| "—".to_owned());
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
            .child(kv_row("Permission policy", permission_policy, rush))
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
