use gpui::{
    AnyElement, ClipboardItem, Context, IntoElement, ParentElement,
    StatefulInteractiveElement as _, Styled, div, px,
};
use gpui_component::{Disableable, IconName, h_flex, input::Input, v_flex};
use gpui_kit_assets::IconName as KitIcon;
use serde_json::Value;

use crate::brand_logos::render_provider_logo;
use crate::models::CliProviderStatus;
use crate::theme::{RushTheme, TYPE_MICRO, action_icon, field_control_sm, ghost_button};

use super::components::{
    DotTone, GROUP_GAP, inline_feedback, neutral_chip, page_title_row, settings_add_row,
    settings_group, settings_row, settings_row_with_leading, soft_button, status_line,
};

/// Width of an API key field with its Save or Clear action.
const KEY_CONTROLS_WIDTH: f32 = 264.0;
use super::{SettingsView, count_noun};

pub fn credential_is_set(credentials: Option<&Value>, field: &str) -> bool {
    credentials
        .and_then(|c| c.get(field))
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty())
}

pub fn profile_api_key_set(credentials: Option<&Value>, profile_id: &str) -> bool {
    credentials
        .and_then(|c| c.get("profiles"))
        .and_then(|p| p.get(profile_id))
        .and_then(|entry| entry.get("api_key"))
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty())
}

/// Readable label for an OAuth session status reported by the server.
pub fn oauth_status_label(status: &str) -> &'static str {
    match status {
        "waiting" => "Waiting for sign-in",
        "connected" => "Signed in",
        "failed" => "Sign-in failed",
        "expired" => "Sign-in expired",
        _ => "Checking status",
    }
}

/// Maps an auto-detected CLI provider status to its Settings row dot, label, and detail copy;
/// `on_server` when the CLIs live on a server on another machine. The CLI's version is a detail
/// for `developer_mode`.
pub fn cli_provider_status_copy(
    cli: &CliProviderStatus,
    on_server: bool,
    developer_mode: bool,
) -> (DotTone, &'static str, Option<String>) {
    match cli.auth_state.as_str() {
        "ready" => {
            let mut details = Vec::new();
            if let Some(plan) = cli.plan.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                details.push(plan.to_owned());
            } else if let Some(account) = cli
                .account
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                details.push(account.to_owned());
            }
            if let Some(version) = cli
                .version
                .as_deref()
                .map(str::trim)
                .filter(|s| developer_mode && !s.is_empty())
            {
                details.push(version.to_owned());
            }
            let note = if !details.is_empty() {
                Some(details.join(" · "))
            } else {
                cli.note.clone()
            };
            (DotTone::Ok, "Connected", note)
        }
        "needs_login" if on_server && super::cli_setup::relays_sign_in(&cli.id) => {
            (DotTone::Live, "Sign in required", None)
        }
        "needs_login" if on_server => (
            DotTone::Live,
            "Sign in required",
            Some(format!(
                "Run `{}` in a terminal on the server",
                cli.login_command
            )),
        ),
        "needs_login" => (
            DotTone::Live,
            "Sign in required",
            Some(format!("Run `{}` in your terminal", cli.login_command)),
        ),
        "not_installed" if on_server => (
            DotTone::Idle,
            "Not installed",
            Some(format!("{} is not on the server", cli.binary)),
        ),
        "not_installed" => (
            DotTone::Idle,
            "Not installed",
            Some(format!("{} not found on PATH", cli.binary)),
        ),
        _ => (DotTone::Bad, "Check failed", cli.note.clone()),
    }
}

pub fn render_providers_section(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let server_ready = view.app_state.read(cx).server_status.is_ready();
    let remote = view.app_state.read(cx).server_is_remote();
    // Remote servers need no CLI probe; local mode refreshes CLIs and usage together.
    let refresh_btn = action_icon(
        "settings-providers-refresh",
        KitIcon::RotateCw,
        if remote {
            "Refresh subscription usage"
        } else if view.cli_providers_loading {
            "Checking providers…"
        } else {
            "Check providers and usage again"
        },
    )
    .loading(view.cli_providers_loading)
    .disabled(view.cli_providers_loading || !server_ready)
    .on_click(cx.listener(|this, _, _, cx| this.refresh_providers(cx)));
    let mut root = v_flex().w_full().gap(GROUP_GAP).child(
        v_flex()
            .w_full()
            .gap_2()
            .child(page_title_row(
                "Providers",
                [refresh_btn.into_any_element()],
                rush,
            ))
            .children(chat_blocker(view, cx).map(|note| inline_feedback(&note, true, rush))),
    );

    if let Some(oauth_card) = render_oauth_card(view, rush, cx) {
        root = root.child(oauth_card);
    }
    if remote {
        root = root.child(super::subscription_oauth::render_subscription_connections(
            view, rush, cx,
        ));
    } else {
        if let Some(setup_card) = super::cli_setup::render_cli_setup_card(view, rush, cx) {
            root = root.child(setup_card);
        }
        root = root.child(render_cli_providers_group(view, rush, cx));
    }
    root = root.child(super::usage::render_subscriptions_card(view, rush, cx));
    root = root.child(render_credentials_group(view, rush, cx));

    root.into_any_element()
}

/// Why chat can't start on this server, when it can't: the one thing this page is for, so it
/// leads the page. The words of the server's usual "no model" error are made plain.
fn chat_blocker(view: &SettingsView, cx: &Context<SettingsView>) -> Option<String> {
    let health = view.app_state.read(cx).health.as_ref()?;
    if health.chat_ready != Some(false) {
        return None;
    }
    let reason = health
        .runtime_unavailable_error
        .as_deref()
        .map(|err| err.strip_prefix("provider error: ").unwrap_or(err).trim())
        .filter(|err| !err.is_empty());
    Some(chat_blocker_copy(reason))
}

/// The note for [`chat_blocker`]: the server's reason, or plain words for its usual one (no
/// model connected), which points at a page the reader is already on.
pub(crate) fn chat_blocker_copy(reason: Option<&str>) -> String {
    const NO_MODEL: [&str; 2] = [
        "Connect your ChatGPT or Claude subscription in Settings → Providers to enable chat on this server.",
        "Connect an OpenAI provider, an Anthropic subscription or a signed-in local CLI to use an available model",
    ];
    match reason {
        Some(reason) if !NO_MODEL.contains(&reason) => format!("Chat can't start: {reason}"),
        _ => {
            "Chat needs a model. Sign in to ChatGPT or Claude, or add an OpenRouter key.".to_owned()
        }
    }
}

fn render_cli_providers_group(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> gpui::Div {
    let server_ready = view.app_state.read(cx).server_status.is_ready();
    let on_server = view.app_state.read(cx).server_is_remote();
    let developer_mode = view.app_state.read(cx).developer_mode;
    let setup_running = view
        .cli_setup
        .as_ref()
        .is_some_and(|state| !state.setup.finished());

    let (ready_count_label, rows): (Option<String>, Vec<AnyElement>) = match &view.cli_providers {
        None => (
            None,
            vec![
                settings_row(
                    "Detecting installed CLIs…",
                    None,
                    None,
                    std::iter::empty::<AnyElement>(),
                    rush,
                )
                .into_any_element(),
            ],
        ),
        Some(Err(err)) => (
            None,
            vec![
                div()
                    .py_3()
                    .child(inline_feedback(err, true, rush))
                    .into_any_element(),
            ],
        ),
        Some(Ok(clis)) => {
            let ready_count = clis.iter().filter(|c| c.auth_state == "ready").count();
            let summary =
                (!clis.is_empty()).then(|| format!("{ready_count} of {} ready", clis.len()));
            let mut rows = Vec::with_capacity(clis.len() + 1);
            for (idx, cli) in clis.iter().enumerate() {
                rows.push(render_cli_provider_row(
                    idx,
                    cli,
                    RowContext {
                        on_server,
                        developer_mode,
                        can_start: server_ready && !setup_running,
                    },
                    rush,
                    cx,
                ));
            }
            if let Some((msg, is_err)) = view.cli_providers_feedback.as_ref() {
                rows.push(
                    div()
                        .py_3()
                        .child(inline_feedback(msg, *is_err, rush))
                        .into_any_element(),
                );
            }
            (summary, rows)
        }
    };

    let trailing = ready_count_label.map(|label| {
        div()
            .text_size(TYPE_MICRO)
            .text_color(rush.text_subtle)
            .child(label)
            .into_any_element()
    });

    settings_group(
        Some(if on_server {
            "Server CLI providers"
        } else {
            "CLI providers"
        }),
        trailing,
        Some(if on_server {
            "Sign in to Codex for ChatGPT or Claude Code for Claude. This server can then use the subscription while your computer is offline."
        } else {
            "Detected on this computer. Sign in through each CLI to use your subscription."
        }),
        rows,
        rush,
    )
}

#[derive(Clone, Copy)]
struct RowContext {
    /// The CLIs live on a server on another machine.
    on_server: bool,
    /// Versions and model counts show only in Developer mode.
    developer_mode: bool,
    /// No install or sign-in is running, and the server answers.
    can_start: bool,
}

fn render_cli_provider_row(
    idx: usize,
    cli: &CliProviderStatus,
    row: RowContext,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let (tone, label, detail) = cli_provider_status_copy(cli, row.on_server, row.developer_mode);
    let mut actions: Vec<AnyElement> = Vec::new();
    if cli.auth_state == "ready" {
        if row.developer_mode && !cli.models.is_empty() {
            actions.push(neutral_chip(
                count_noun(cli.models.len(), "model", "models"),
                false,
                rush,
            ));
        }
    } else if row.on_server && cli.auth_state == "not_installed" {
        let target = cli.clone();
        actions.push(
            soft_button(("cli-install-on-server", idx), cx, rush)
                .label("Install on server")
                .disabled(!row.can_start)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.start_cli_setup(&target, true, window, cx);
                }))
                .into_any_element(),
        );
    } else if row.on_server
        && cli.auth_state == "needs_login"
        && super::cli_setup::relays_sign_in(&cli.id)
    {
        let target = cli.clone();
        actions.push(
            soft_button(("cli-sign-in-on-server", idx), cx, rush)
                .label("Sign in on server")
                .disabled(!row.can_start)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.start_cli_setup(&target, false, window, cx);
                }))
                .into_any_element(),
        );
    } else if cli.auth_state == "needs_login" {
        let cmd = cli.login_command.clone();
        actions.push(
            action_icon(
                ("cli-copy-login", idx),
                KitIcon::Copy,
                format!("Copy {} sign-in command", cli.name),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(cmd.clone()));
                this.cli_providers_feedback = Some((format!("Copied `{cmd}`."), false));
                this.hide_note_later(|v| Some(&mut v.cli_providers_feedback), cx);
                cx.notify();
            }))
            .into_any_element(),
        );
    }

    settings_row_with_leading(
        render_provider_logo(&cli.id, 20.0, cx),
        cli.name.clone(),
        Some(status_line(tone, label, detail.as_deref(), false, rush)),
        None,
        actions,
        rush,
    )
    .into_any_element()
}

fn render_oauth_card(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> Option<gpui::Div> {
    let session = view.oauth_session.as_ref()?;
    let tone = match session.status.as_str() {
        "connected" => DotTone::Ok,
        "failed" | "expired" => DotTone::Bad,
        _ => DotTone::Live,
    };

    // The browser opened on its own, so opening the page again is a quiet icon.
    let open_again = action_icon(
        "oauth-open-browser",
        KitIcon::ExternalLink,
        "Open the sign-in page again",
    )
    .on_click(cx.listener(|this, _, _, cx| {
        if let Some(url) = this.oauth_session.as_ref().map(|s| s.auth_url.clone()) {
            this.app_state.update(cx, |s, _| s.open_external_url(&url));
        }
    }));

    let dismiss_btn = action_icon(
        "oauth-dismiss",
        KitIcon::X,
        if session.status == "waiting" {
            "Cancel sign-in"
        } else {
            "Dismiss"
        },
    )
    .on_click(cx.listener(|this, _, _, cx| {
        this.dismiss_oauth_session(cx);
    }));

    let row = settings_row(
        session.label.clone(),
        Some(status_line(
            tone,
            oauth_status_label(&session.status),
            session.message.as_deref(),
            false,
            rush,
        )),
        Some(
            "Finish signing in in your browser. RushDino picks up the result automatically."
                .to_owned(),
        ),
        [
            open_again.into_any_element(),
            dismiss_btn.into_any_element(),
        ],
        rush,
    )
    .into_any_element();

    Some(settings_group(Some("Sign-in"), None, None, [row], rush))
}

/// The API keys this page takes: the field, the row's name (what the key unlocks, with the
/// service when the name alone doesn't say it), and the logo id.
const KEY_DEFS: [(&str, &str, Option<&str>); 5] = [
    ("openrouter_api_key", "OpenRouter", None),
    ("vercel_api_key", "Vercel AI Gateway", None),
    ("gemini_api_key", "Image generation", Some("Gemini")),
    ("tinyfish_api_key", "Web search", Some("TinyFish")),
    ("typesafe_api_key", "Memory review", Some("TypeSafe")),
];

/// Saved keys show as rows that can be removed; a key not saved yet waits behind "Add a key",
/// so the group stays short until someone means to paste one.
fn render_credentials_group(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> gpui::Div {
    let creds = view.credentials.as_ref();
    let profile_key_set = |kind: &str| {
        view.profiles
            .iter()
            .find(|p| p.provider_kind == kind)
            .is_some_and(|p| profile_api_key_set(creds, &p.id))
    };
    let is_set = |field: &str| match field {
        "openrouter_api_key" => profile_key_set("openrouter"),
        "vercel_api_key" => profile_key_set("vercel"),
        other => credential_is_set(creds, other),
    };

    let server_ready = view.app_state.read(cx).server_status.is_ready();
    let mut rows: Vec<AnyElement> = Vec::new();
    let mut unsaved = 0;
    for (idx, (field, label, service)) in KEY_DEFS.into_iter().enumerate() {
        let Some(input_state) = view.credential_inputs.get(field) else {
            continue;
        };
        let saved = is_set(field);
        let typed = !input_state.read(cx).value().trim().is_empty();
        if !saved {
            unsaved += 1;
        }
        // A key being typed stays in view even if "Add a key" closes.
        if !saved && !view.adding_keys && !typed {
            continue;
        }

        let trailing: Vec<AnyElement> = if saved && !typed {
            let field_clear = field.to_owned();
            vec![
                action_icon(
                    ("cred-clear", idx),
                    KitIcon::Trash,
                    format!("Remove the {label} key"),
                )
                .disabled(view.saving_credentials || !server_ready)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.save_credential_field(&field_clear, true, Some(window), cx);
                }))
                .into_any_element(),
            ]
        } else {
            // The field gives the row its room, so every field starts at the same x and every
            // row ends flush right; Save shows once a key is typed.
            let field_save = field.to_owned();
            let save = typed.then(|| {
                soft_button(("cred-save", idx), cx, rush)
                    .label("Save")
                    .disabled(view.saving_credentials || !server_ready)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.save_credential_field(&field_save, false, Some(window), cx);
                    }))
                    .into_any_element()
            });
            vec![
                h_flex()
                    .w(px(KEY_CONTROLS_WIDTH))
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(field_control_sm(Input::new(input_state)).mask_toggle()),
                    )
                    .children(save)
                    .into_any_element(),
            ]
        };

        let status = if saved {
            Some(status_line(DotTone::Ok, "Saved", service, false, rush))
        } else {
            service.map(|service| status_line(DotTone::Idle, service, None, false, rush))
        };
        rows.push(
            settings_row_with_leading(
                render_provider_logo(field, 20.0, cx),
                label,
                status,
                None,
                trailing,
                rush,
            )
            .into_any_element(),
        );
    }

    if let Some((msg, is_err)) = view.credentials_feedback.as_ref() {
        rows.push(
            div()
                .py_3()
                .child(inline_feedback(msg, *is_err, rush))
                .into_any_element(),
        );
    }

    // Open until the page is left.
    if unsaved > 0 && !view.adding_keys {
        rows.push(
            settings_add_row("settings-add-key", "Add a key", rush)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.adding_keys = true;
                    cx.notify();
                }))
                .into_any_element(),
        );
    }

    // A quiet header action: the rows below stay the main thing in this group.
    let openrouter_btn = ghost_button("settings-openrouter-oauth")
        .icon(IconName::ExternalLink)
        .label("Connect OpenRouter")
        .disabled(view.oauth_busy || !server_ready)
        .on_click(cx.listener(|this, _, _, cx| {
            this.start_openrouter_oauth(cx);
        }));

    settings_group(
        Some("API keys"),
        Some(openrouter_btn.into_any_element()),
        None,
        rows,
        rush,
    )
}
