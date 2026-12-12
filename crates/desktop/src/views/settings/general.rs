use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement,
    StatefulInteractiveElement as _, Styled, div, prelude::FluentBuilder as _,
};
use gpui_component::{Disableable, Sizable as _, h_flex, switch::Switch, tooltip::Tooltip, v_flex};
use gpui_kit_assets::IconName as KitIcon;
use serde_json::Value;

use crate::brand_logos::render_provider_logo;
use crate::client::ServerKind;
use crate::fonts::MONO_FONT_FAMILY;
use crate::models::{ProviderKind, UpdateMode};
use crate::state::{ServerStatus, SettingsSectionKind};
use crate::theme::{AppearancePreference, RushTheme, TYPE_MICRO, kv_row};

use super::SettingsView;
use super::components::{
    DotTone, GROUP_GAP, inline_feedback, page_header, segmented_control, settings_group,
    settings_row, settings_row_with_leading, soft_button, status_line,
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

/// Executable presence on this computer; never runs a CLI or inspects its sign-in state.
pub(crate) struct DesktopCli {
    pub(crate) name: &'static str,
    pub(crate) path: Option<std::path::PathBuf>,
}

pub(crate) fn detect_desktop_clis() -> Vec<DesktopCli> {
    let mut dirs: Vec<_> = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    if let Some(home) = dirs::home_dir() {
        dirs.extend(
            [
                ".local/bin",
                ".opencode/bin",
                ".gemini/bin",
                ".gemini/antigravity-cli/bin",
                ".npm-global/bin",
                ".bun/bin",
                ".volta/bin",
                ".cargo/bin",
            ]
            .into_iter()
            .map(|dir| home.join(dir)),
        );
        if let Ok(entries) = std::fs::read_dir(home.join(".nvm/versions/node")) {
            let mut node_dirs: Vec<_> = entries
                .flatten()
                .map(|entry| entry.path().join("bin"))
                .collect();
            node_dirs.sort();
            node_dirs.reverse();
            dirs.extend(node_dirs);
        }
    }
    if !cfg!(windows) {
        dirs.extend(
            ["/opt/homebrew/bin", "/usr/local/bin"]
                .into_iter()
                .map(std::path::PathBuf::from),
        );
    }
    detect_desktop_clis_in(&dirs)
}

fn detect_desktop_clis_in(dirs: &[std::path::PathBuf]) -> Vec<DesktopCli> {
    ["codex", "claude", "agy", "opencode"]
        .into_iter()
        .map(|name| {
            let path = dirs
                .iter()
                .flat_map(|dir| {
                    let mut candidates = vec![dir.join(name)];
                    if cfg!(windows) {
                        candidates.extend(
                            ["exe", "cmd", "bat"]
                                .into_iter()
                                .map(|ext| dir.join(format!("{name}.{ext}"))),
                        );
                    }
                    candidates
                })
                .find(|path| {
                    let Ok(metadata) = std::fs::metadata(path) else {
                        return false;
                    };
                    if !metadata.is_file() {
                        return false;
                    }
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        metadata.permissions().mode() & 0o111 != 0
                    }
                    #[cfg(not(unix))]
                    {
                        true
                    }
                });
            DesktopCli { name, path }
        })
        .collect()
}

#[cfg(all(test, unix))]
mod desktop_cli_tests {
    use super::detect_desktop_clis_in;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn detects_executable_files_without_running_them() {
        let dir = tempfile::tempdir().unwrap();
        let codex = dir.path().join("codex");
        let marker = dir.path().join("executed");
        std::fs::write(&codex, format!("#!/bin/sh\ntouch '{}'\n", marker.display())).unwrap();
        std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).unwrap();
        let claude = dir.path().join("claude");
        std::fs::write(&claude, "not executable").unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o644)).unwrap();

        let clis = detect_desktop_clis_in(&[dir.path().to_path_buf()]);
        assert_eq!(clis[0].path.as_deref(), Some(codex.as_path()));
        assert!(clis[1..].iter().all(|cli| cli.path.is_none()));
        assert!(!marker.exists());
    }
}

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

pub fn render_general_section(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let update_rows = render_update_rows(view, rush, cx);
    let state = view.app_state.read(cx);
    let appearance = state.appearance;
    let server_status = state.server_status.clone();
    let health = state.health.clone();
    let active_server = state.active_server.clone();
    let api_base_url = state.api.as_ref().map(|a| a.base_url.clone());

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
            (ServerKind::Remote, false) => Some(format!(
                "{} · {}",
                info.name,
                network_label(
                    info.api_url.as_deref(),
                    info.api_url
                        .as_deref()
                        .and_then(crate::client::tls::pin_for)
                        .is_some()
                )
            )),
            (ServerKind::Local, true) => Some(format!("{} · Local (env)", info.name)),
            (ServerKind::Local, false) => Some(format!("{} · Local", info.name)),
        },
        None if matches!(server_status, ServerStatus::Unconfigured) => {
            Some("Not configured".to_owned())
        }
        None => None,
    };

    let config_port = view
        .config
        .as_ref()
        .and_then(|c| c.get("port").and_then(Value::as_u64))
        .map(|p| p as u16);

    let active_port = api_base_url
        .as_deref()
        .and_then(extract_port_from_url)
        .or(config_port);

    let (chat_tone, chat_label) = match health.as_ref().and_then(|h| h.chat_ready) {
        Some(true) => (DotTone::Ok, "Chat ready"),
        Some(false) => (DotTone::Idle, "Chat needs setup"),
        None => (DotTone::Idle, "Chat status unknown"),
    };

    // The version has its own row (Version), so Health says only the port and provider.
    let mut health_parts: Vec<String> = Vec::new();
    if let Some(port) = active_port {
        health_parts.push(format!("Port {port}"));
    }
    if let Some(provider) = health
        .as_ref()
        .and_then(|h| h.provider.as_deref())
        .filter(|provider| !provider.is_empty() && *provider != "unavailable")
    {
        health_parts.push(format!("Provider {}", provider_display_name(provider)));
    }

    let switch_server_btn = soft_button("settings-server-switch", cx, rush)
        .label("Switch server")
        .on_click(cx.listener(|this, _, _, cx| {
            this.app_state.update(cx, |s, cx| s.open_server_connect(cx));
        }));

    let reconnect_btn =
        crate::theme::action_icon("settings-server-reconnect", KitIcon::RotateCw, "Reconnect")
            .on_click(cx.listener(|this, _, _, cx| {
                this.app_state.update(cx, |s, cx| s.retry_connect(cx));
            }));

    let connection_detail = match (server_mode_label, srv_detail) {
        (Some(mode), Some(err)) => Some(format!("{mode} · {err}")),
        (Some(mode), None) => Some(mode),
        (None, Some(err)) => Some(err.to_owned()),
        (None, None) => None,
    };

    // State and where the server runs on one line; the raw address shows on hover.
    let connection_status = status_line(
        srv_tone,
        srv_label,
        connection_detail.as_deref(),
        false,
        rush,
    );
    let connection_status = match api_base_url.clone() {
        Some(address) => div()
            .id("settings-connection-status")
            .tooltip(move |window, cx| Tooltip::new(address.clone()).build(window, cx))
            .child(connection_status)
            .into_any_element(),
        None => connection_status,
    };
    let mut server_rows = vec![
        settings_row(
            "Connection",
            Some(connection_status),
            None,
            [
                switch_server_btn.into_any_element(),
                reconnect_btn.into_any_element(),
            ],
            rush,
        )
        .into_any_element(),
        settings_row(
            "Health",
            Some(status_line(
                chat_tone,
                chat_label,
                (!health_parts.is_empty())
                    .then(|| health_parts.join(" · "))
                    .as_deref(),
                false,
                rush,
            )),
            None,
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
        let provider_error = err.strip_prefix("provider error: ");
        let detail = match provider_error.unwrap_or(err) {
            "Connect an OpenAI provider, an Anthropic subscription or a signed-in local CLI to use an available model" => {
                "Connect ChatGPT or Claude in Providers to enable chat on this server."
            }
            other => other,
        };
        let actions = provider_error
            .map(|_| {
                soft_button("settings-health-providers", cx, rush)
                    .label("Open providers")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.app_state.update(cx, |state, cx| {
                            state.navigate_settings(SettingsSectionKind::Providers, cx);
                        });
                    }))
                    .into_any_element()
            })
            .into_iter();
        server_rows.push(
            settings_row(
                "Chat unavailable",
                None,
                Some(detail.to_owned()),
                actions,
                rush,
            )
            .into_any_element(),
        );
    }

    if let Some(host) = view.server_host.as_ref().filter(|_| {
        active_server
            .as_ref()
            .is_some_and(|s| s.kind == ServerKind::Remote)
    }) {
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

    let servers = view.app_state.read(cx).transfer_servers();
    let has_local = servers
        .iter()
        .any(|server| server.kind == ServerKind::Local);
    let mut transfer_actions = Vec::new();
    let background = view
        .move_data
        .as_ref()
        .and_then(|data| data.background_status());
    if servers.len() >= 2 || background.is_some() {
        transfer_actions.push(
            soft_button("settings-move-data", cx, rush)
                .label(
                    background
                        .as_ref()
                        .map_or("Move data…", |(label, _)| *label),
                )
                .on_click(cx.listener(|this, _, window, cx| this.open_move_data(window, cx)))
                .into_any_element(),
        );
    }
    if !has_local || servers.len() < 2 {
        transfer_actions.push(
            soft_button("settings-transfer-connect", cx, rush)
                .label(if has_local {
                    "Connect a server"
                } else {
                    "Connect this computer"
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.app_state.update(cx, |s, cx| s.open_server_connect(cx));
                }))
                .into_any_element(),
        );
    }
    let detail = if let Some((_, status)) = background {
        status
    } else if !has_local {
        match &state.local_data_folder {
            Some(folder) => format!("Found the data folder at {}. Connect to its local server to copy data.", folder.display()),
            None => "Start the RushDino CLI server on this computer, then connect to it once to copy its data.".to_owned(),
        }
    } else if servers.len() < 2 {
        "Connect a remote server to copy data from this computer.".to_owned()
    } else {
        "Copy or move bots, chats, Memory, Spaces and settings between servers.".to_owned()
    };
    server_rows.push(
        settings_row("Move data", None, Some(detail), transfer_actions, rush).into_any_element(),
    );

    // The installed version and how it updates belong to the server it runs.
    server_rows.extend(update_rows);
    let server_group = settings_group(Some("Server"), None, None, server_rows, rush);

    let refresh_clis_btn = crate::theme::action_icon(
        "settings-refresh-clis",
        KitIcon::RotateCw,
        "Refresh coding agent CLIs",
    )
    .on_click(cx.listener(|this, _, _, cx| {
        this.desktop_clis = detect_desktop_clis();
        cx.notify();
    }));

    let available = view
        .desktop_clis
        .iter()
        .filter(|cli| cli.path.is_some())
        .count();
    let cli_summary = format!("{available} of {} found", view.desktop_clis.len());
    let clis_rows = view
        .desktop_clis
        .iter()
        .map(|cli| {
            settings_row_with_leading(
                render_provider_logo(cli.name, 20.0, cx),
                cli.name,
                Some(status_line(
                    if cli.path.is_some() {
                        DotTone::Ok
                    } else {
                        DotTone::Idle
                    },
                    if cli.path.is_some() {
                        "Installed"
                    } else {
                        "Not found"
                    },
                    cli.path.as_deref().and_then(|path| path.to_str()),
                    true,
                    rush,
                )),
                None,
                std::iter::empty::<AnyElement>(),
                rush,
            )
            .into_any_element()
        })
        .collect::<Vec<_>>();
    let cli_trailing = h_flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .text_size(TYPE_MICRO)
                .text_color(rush.text_subtle)
                .child(cli_summary),
        )
        .child(refresh_clis_btn)
        .into_any_element();
    let clis_group = settings_group(
        Some("Coding agent CLIs on this computer"),
        Some(cli_trailing),
        Some("Installation only. A remote server uses its own providers and CLIs."),
        clis_rows,
        rush,
    );

    let developer_mode = state.developer_mode;
    let app_for_developer = view.app_state.clone();
    let developer_row = settings_row(
        "Developer mode",
        None,
        Some(
            "Show runtime configuration, detailed Metrics tabs, message traces, and the bot panel's Developer section."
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
        .child(clis_group)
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

/// The installed version with its update state, the update mode, and any update problem: rows
/// of the Server group.
fn render_update_rows(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> Vec<AnyElement> {
    let state = view.app_state.read(cx);
    let has_api = state.api.is_some();
    let health_version = state.health.as_ref().and_then(|h| h.version.clone());
    let status = view.update_status.as_ref();

    let (tone, summary) = match status {
        Some(s) if s.interrupted_install.is_some() => (DotTone::Bad, "Repair required"),
        Some(s) if s.failure.is_some() => (DotTone::Bad, "Update failed"),
        Some(s) if s.staged.is_some() => (DotTone::Live, "Update ready"),
        Some(s) if s.apply_requested => (DotTone::Live, "Update queued"),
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

    let mut detail_parts: Vec<String> = Vec::new();
    if let Some(held) = status.and_then(|s| s.held_version.as_deref()) {
        detail_parts.push(format!(
            "Pinned hold on v{held}; automatic upgrades are skipped"
        ));
    }
    if let Some(last) = status.and_then(|s| s.last_update.as_ref()) {
        detail_parts.push(format!(
            "Last installed v{} ({})",
            last.version, last.status
        ));
    }
    if let Some(check) = status.and_then(|s| s.last_check.as_ref()) {
        let short_ts = check.at.split('T').next().unwrap_or(&check.at);
        if let Some(err) = check.error.as_deref() {
            detail_parts.push(format!("Last check ({short_ts}) failed: {err}"));
        } else {
            detail_parts.push(format!("Last checked {short_ts}"));
        }
    }
    if let Some(s) = status
        && (!s.managed_service || !s.install_supported)
    {
        detail_parts.push("Self-install runs only on managed service installs.".to_owned());
    }

    let check_btn = crate::theme::action_icon(
        "settings-updates-check",
        KitIcon::RotateCw,
        if view.update_busy {
            "Checking for updates…"
        } else {
            "Check for updates"
        },
    )
    .loading(view.update_busy)
    .disabled(view.update_busy || !has_api)
    .on_click(cx.listener(|this, _, _, cx| this.check_updates(cx)));

    let mut actions = vec![check_btn.into_any_element()];
    if let Some(s) = status
        && s.failure.is_some()
        && s.interrupted_install.is_none()
        && s.managed_service
        && s.install_supported
    {
        let retry_btn = soft_button("settings-updates-retry", cx, rush)
            .label("Retry update")
            .disabled(view.update_busy || !has_api)
            .on_click(cx.listener(|this, _, _, cx| this.retry_update(cx)));
        actions.push(retry_btn.into_any_element());
    }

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
        let settings_view = cx.entity().downgrade();
        let active_mode = s.mode.unwrap_or(s.effective_mode);
        let mode_detail = if s.mode.is_none() {
            format!(
                "Defaulting to {} for this installation.",
                s.effective_mode.as_str_label()
            )
        } else {
            "Applies to future stable releases.".to_owned()
        };
        rows.push(
            settings_row(
                "Update mode",
                None,
                Some(mode_detail),
                [segmented_control(
                    "settings-updates-mode",
                    &[
                        (UpdateMode::Auto, "Auto"),
                        (UpdateMode::Download, "Download only"),
                        (UpdateMode::Off, "Off"),
                    ],
                    active_mode,
                    rush,
                    move |mode, _, cx| {
                        let _ = settings_view.update(cx, |this, cx| this.set_update_mode(mode, cx));
                    },
                )],
                rush,
            )
            .into_any_element(),
        );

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

impl UpdateMode {
    fn as_str_label(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Download => "download only",
            Self::Off => "off",
        }
    }
}
