//! Settings › Providers: the models the bots think with and the services they call with a key.
//! Under Models, each account is one row (a subscription sign-in, a coding CLI signed in on the server's
//! machine, or a model API key): whether it is ready, its plan, and the quota closest to running
//! out; a row with quota opens to every window. Services (web search, image generation, memory
//! review) are keys too, so they live here and not on Connectors, which holds MCP servers. What
//! can still be added follows in two columns, as on Connectors.

use std::collections::HashMap;

use gpui::{
    Anchor, AnyElement, ClipboardItem, Context, InteractiveElement as _, IntoElement,
    ParentElement, StatefulInteractiveElement as _, Styled, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable, Icon,
    menu::{DropdownMenu as _, PopupMenuItem},
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;
use serde_json::Value;

use crate::brand_logos::render_provider_logo;
use crate::models::{CliProviderStatus, SubscriptionMetrics};
use crate::theme::{RushTheme, TYPE_SECONDARY, action_icon, secondary_button};

use super::SettingsView;
use super::components::{
    DotTone, GROUP_GAP, inline_feedback, page_title_row, settings_group, settings_row,
    settings_row_with_leading, status_line,
};
use super::connectors::{Panel, ROW_LOGO, RowView, section};
use super::usage::{
    awaiting_usage, headline_window, plan_label, quota_meter, render_quota_details,
};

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

/// Model keys this page takes, each saved on that provider's profile: the credentials field,
/// the row's name, and what it brings.
pub(crate) const MODEL_KEYS: [(&str, &str, &str); 2] = [
    (
        "openrouter_api_key",
        "OpenRouter",
        "Hundreds of models, one key.",
    ),
    (
        "vercel_api_key",
        "Vercel AI Gateway",
        "Models through your Vercel key.",
    ),
];

/// Services that take an API key and give bots one more ability, named by that ability: the
/// credentials field, the row's title, the service that issues the key, and what the key is
/// for (said in its dialog).
pub(crate) const SERVICE_KEYS: [(&str, &str, &str, &str); 3] = [
    (
        "tinyfish_api_key",
        "Web search",
        "TinyFish",
        "Bots use it to search and read the web.",
    ),
    (
        "gemini_api_key",
        "Image generation",
        "Gemini",
        "Bots use it to make and edit images.",
    ),
    (
        "typesafe_api_key",
        "Memory review",
        "TypeSafe",
        "Dreaming uses it to review what bots remember.",
    ),
];

impl SettingsView {
    /// Whether the server holds a key for `field`: a model key on its provider's profile, a
    /// tool key in the credentials.
    pub(crate) fn key_saved(&self, field: &str) -> bool {
        let creds = self.credentials.as_ref();
        let on_profile = |kind: &str| {
            self.profiles
                .iter()
                .find(|p| p.provider_kind == kind)
                .is_some_and(|p| profile_api_key_set(creds, &p.id))
        };
        match field {
            "openrouter_api_key" => on_profile("openrouter"),
            "vercel_api_key" => on_profile("vercel"),
            other => credential_is_set(creds, other),
        }
    }
}

/// The provider a coding CLI signs in to, as subscriptions name it.
fn provider_of_cli(cli_id: &str) -> &str {
    match cli_id {
        "codex" => "openai",
        "claude" => "anthropic",
        other => other,
    }
}

/// What people call the account behind a provider: ChatGPT, not OpenAI Codex.
fn provider_account_name(provider: &str) -> Option<&'static str> {
    match provider {
        "openai" => Some("ChatGPT"),
        "anthropic" => Some("Claude"),
        "antigravity" => Some("Google Antigravity"),
        "opencode" => Some("OpenCode"),
        _ => None,
    }
}

/// One account the bots can think with. A coding CLI and the plan it reads usage from are one
/// account, not two rows.
#[derive(Debug, PartialEq)]
pub(crate) struct Account<'a> {
    /// Stays the same across reloads: the subscription's profile, else the CLI or key.
    pub key: String,
    pub name: String,
    /// What [`render_provider_logo`] draws.
    pub logo: String,
    pub sub: Option<&'a SubscriptionMetrics>,
    pub cli: Option<&'a CliProviderStatus>,
    /// A model API key, by its credentials field.
    pub key_field: Option<&'static str>,
}

/// Every account, in the order the server reports plans: each plan, with the coding CLI that
/// reads it (`cli:<id>`, else the first plan of the same provider); then CLIs found without a
/// plan; then saved model keys. CLIs that are not installed are offered under Add instead.
pub(crate) fn accounts<'a>(
    subs: &'a [SubscriptionMetrics],
    clis: &'a [CliProviderStatus],
    saved_keys: &[&'static str],
) -> Vec<Account<'a>> {
    let mut rows: Vec<Account<'a>> = subs
        .iter()
        .map(|sub| Account {
            key: sub.profile_id.clone(),
            name: String::new(),
            logo: sub.provider.clone(),
            sub: Some(sub),
            cli: None,
            key_field: None,
        })
        .collect();
    for cli in clis.iter().filter(|cli| cli.auth_state != "not_installed") {
        let own = format!("cli:{}", cli.id);
        let provider = provider_of_cli(&cli.id);
        let joined = rows
            .iter()
            .position(|row| row.cli.is_none() && row.sub.is_some_and(|s| s.profile_id == own))
            .or_else(|| {
                rows.iter().position(|row| {
                    row.cli.is_none() && row.sub.is_some_and(|s| s.provider == provider)
                })
            });
        match joined {
            Some(index) => rows[index].cli = Some(cli),
            None => rows.push(Account {
                key: own,
                name: String::new(),
                logo: cli.id.clone(),
                sub: None,
                cli: Some(cli),
                key_field: None,
            }),
        }
    }
    for (field, name, _) in MODEL_KEYS {
        if saved_keys.contains(&field) {
            rows.push(Account {
                key: field.to_owned(),
                name: name.to_owned(),
                logo: field.to_owned(),
                sub: None,
                cli: None,
                key_field: Some(field),
            });
        }
    }

    // Name each by the provider's account (ChatGPT, Claude), unless two share a provider:
    // then each keeps its own name.
    let provider_of = |row: &Account| -> Option<String> {
        row.sub
            .map(|s| s.provider.clone())
            .or_else(|| row.cli.map(|c| provider_of_cli(&c.id).to_owned()))
    };
    let mut per_provider: HashMap<String, usize> = HashMap::new();
    for row in &rows {
        if let Some(provider) = provider_of(row) {
            *per_provider.entry(provider).or_default() += 1;
        }
    }
    for row in &mut rows {
        if row.key_field.is_some() {
            continue;
        }
        let provider = provider_of(row).unwrap_or_default();
        let own_name = row
            .sub
            .map(|s| s.profile_name.clone())
            .or_else(|| row.cli.map(|c| c.name.clone()))
            .unwrap_or_default();
        row.name = match provider_account_name(&provider) {
            Some(name) if per_provider.get(&provider) == Some(&1) => name.to_owned(),
            _ => own_name,
        };
    }
    rows
}

/// An account's state line: Ready with its plan and anything odd about its usage, else what
/// it needs. The CLI's version is a detail for `developer_mode`.
pub(crate) fn account_status(
    account: &Account,
    developer_mode: bool,
) -> (DotTone, &'static str, Option<String>) {
    if account.key_field.is_some() {
        return (DotTone::Ok, "Ready", Some("API key".to_owned()));
    }
    let cli_ready = account.cli.is_some_and(|cli| cli.auth_state == "ready");
    let sub_signed_in = account.sub.is_some_and(|sub| sub.status != "disconnected");
    if !cli_ready && !sub_signed_in {
        return match account.cli {
            Some(cli) if cli.auth_state == "needs_login" => (
                DotTone::Attention,
                "Sign in required",
                Some(format!("Run `{}` in your terminal", cli.login_command)),
            ),
            Some(cli) if account.sub.is_none() => (DotTone::Bad, "Check failed", cli.note.clone()),
            _ => (DotTone::Attention, "Sign in required", None),
        };
    }

    let mut parts: Vec<String> = Vec::new();
    let plan = account
        .cli
        .and_then(|cli| cli.plan.as_deref())
        .map(str::trim)
        .filter(|plan| !plan.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            account
                .sub
                .and_then(|sub| sub.plan_type.as_deref())
                .and_then(plan_label)
        });
    parts.extend(plan);
    if let Some(sub) = account.sub {
        let usage = if sub.is_using_credits() {
            Some("Using credits")
        } else if sub.status == "disconnected" {
            Some("Usage needs a new sign-in")
        } else if awaiting_usage(sub) {
            Some("Waiting for usage")
        } else if sub.status == "stale" {
            Some("Usage out of date")
        } else if sub.status == "unavailable" {
            Some("Usage unavailable")
        } else {
            None
        };
        parts.extend(usage.map(str::to_owned));
    }
    if developer_mode
        && let Some(cli) = account.cli
        && let Some(version) = cli.version.as_deref().map(str::trim)
        && !version.is_empty()
    {
        parts.push(version.to_owned());
    }
    let detail = (!parts.is_empty()).then(|| parts.join(" · "));
    (DotTone::Ok, "Ready", detail)
}

/// Whether an account's row opens to more: its quota windows, credits or a usage error.
fn has_usage_details(sub: &SubscriptionMetrics) -> bool {
    !sub.windows.is_empty()
        || sub.credits.is_some()
        || sub.error.as_deref().is_some_and(|e| !e.trim().is_empty())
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
        "settings-models-refresh",
        KitIcon::RotateCw,
        if remote {
            "Refresh usage"
        } else if view.cli_providers_loading {
            "Checking accounts…"
        } else {
            "Check accounts and usage again"
        },
    )
    .loading(view.cli_providers_loading)
    .disabled(view.cli_providers_loading || !server_ready)
    .on_click(cx.listener(|this, _, _, cx| this.refresh_models(cx)));

    let mut notes: Vec<AnyElement> = Vec::new();
    if let Some(note) = chat_blocker(view, cx) {
        notes.push(inline_feedback(&note, true, rush));
    }
    for (message, is_error) in [&view.cli_providers_feedback, &view.credentials_feedback]
        .into_iter()
        .flatten()
    {
        notes.push(inline_feedback(message, *is_error, rush));
    }
    let header = v_flex()
        .w_full()
        .gap_1()
        .child(page_title_row(
            "Providers",
            [refresh_btn.into_any_element()],
            rush,
        ))
        .child(
            div()
                .text_size(TYPE_SECONDARY)
                .text_color(rush.text_muted)
                .child("Models your bots think with and services they use with a key."),
        )
        .when(!notes.is_empty(), |this| {
            this.child(v_flex().pt_2().gap_1().children(notes))
        });
    let mut root = v_flex().w_full().gap(GROUP_GAP).child(header);

    if let Some(oauth_card) = render_oauth_card(view, rush, cx) {
        root = root.child(oauth_card);
    }
    if let Some(sign_in) = super::subscription_oauth::render_sign_in_session(view, rush, cx) {
        root = root.child(sign_in);
    }
    if let Some(accounts) = render_accounts(view, rush, cx) {
        root = root.child(accounts);
    }
    if let Some(services) = render_services(view, rush, cx) {
        root = root.child(services);
    }
    if let Some(add) = render_add(view, rush, cx) {
        root = root.child(add);
    }
    root.into_any_element()
}

/// Models: one row per account, with its state, the quota closest to running out and what can
/// be done with it.
fn render_accounts(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> Option<AnyElement> {
    let state = view.app_state.read(cx);
    let subs = state.subscriptions.clone();
    let remote = state.server_is_remote();
    let developer_mode = state.developer_mode;
    let clis: Vec<CliProviderStatus> = match &view.cli_providers {
        Some(Ok(clis)) if !remote => clis.clone(),
        _ => Vec::new(),
    };
    let saved_keys: Vec<&'static str> = MODEL_KEYS
        .iter()
        .map(|(field, _, _)| *field)
        .filter(|field| view.key_saved(field))
        .collect();
    let list = accounts(&subs, &clis, &saved_keys);

    let mut rows: Vec<AnyElement> = Vec::new();
    match &view.cli_providers {
        None if !remote && list.is_empty() => rows.push(
            settings_row(
                "Looking for accounts…",
                None,
                None,
                std::iter::empty::<AnyElement>(),
                rush,
            )
            .into_any_element(),
        ),
        Some(Err(err)) if !remote => rows.push(
            div()
                .py_3()
                .child(inline_feedback(
                    &crate::theme::plain_reason(err),
                    true,
                    rush,
                ))
                .into_any_element(),
        ),
        _ => {}
    }
    for (idx, account) in list.iter().enumerate() {
        rows.push(account_row(
            view,
            idx,
            account,
            remote,
            developer_mode,
            rush,
            cx,
        ));
    }
    if rows.is_empty() {
        return None;
    }
    Some(settings_group(Some("Models"), None, None, rows, rush).into_any_element())
}

#[allow(clippy::too_many_arguments)]
fn account_row(
    view: &SettingsView,
    idx: usize,
    account: &Account,
    remote: bool,
    developer_mode: bool,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let (tone, label, detail) = account_status(account, developer_mode);
    let expandable = account.sub.is_some_and(has_usage_details);
    let expanded = expandable && view.expanded_accounts.contains(&account.key);
    let busy = !view.app_state.read(cx).server_status.is_ready()
        || view.subscription_sign_in_busy
        || view.subscription_sign_in.as_ref().is_some_and(|s| s.busy);

    let mut trailing: Vec<AnyElement> = Vec::new();
    // At rest, the quota closest to running out; opened, every window shows below instead.
    if !expanded
        && let Some(sub) = account.sub
        && let Some(window) = headline_window(sub)
    {
        trailing.push(quota_meter(window, sub.is_using_credits(), rush));
    }

    // A plan on this server that lost its sign-in signs in again from here.
    let sign_in_kind = account
        .sub
        .filter(|_| remote)
        .and_then(|sub| match sub.provider.as_str() {
            "openai" => Some(("openai", "ChatGPT")),
            "anthropic" => Some(("anthropic", "Claude")),
            _ => None,
        });
    let signed_out = account.sub.is_some_and(|sub| sub.status == "disconnected");
    if let Some((kind, name)) = sign_in_kind
        && signed_out
    {
        trailing.push(
            secondary_button(("account-sign-in", idx))
                .label("Sign in")
                .disabled(busy)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.start_subscription_sign_in(kind, name, window, cx)
                }))
                .into_any_element(),
        );
    }
    // A CLI on this computer signs in from a terminal: copy its command.
    if let Some(cli) = account.cli.filter(|cli| cli.auth_state == "needs_login") {
        let cmd = cli.login_command.clone();
        trailing.push(
            action_icon(
                ("account-copy-login", idx),
                KitIcon::Copy,
                format!("Copy the {} sign-in command", cli.name),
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
    if expandable {
        trailing.push(
            Icon::new(if expanded {
                KitIcon::ChevronUp
            } else {
                KitIcon::ChevronDown
            })
            .size(px(14.0))
            .text_color(rush.icon)
            .into_any_element(),
        );
    }

    // The rare actions wait in a ⋯ menu.
    let mut menu_items: Vec<MenuItem> = Vec::new();
    if let Some((kind, name)) = sign_in_kind
        && !signed_out
    {
        menu_items.push(MenuItem::SignInAgain(kind, name));
    }
    if let Some(field) = account.key_field {
        menu_items.push(MenuItem::ReplaceKey(field));
        menu_items.push(MenuItem::RemoveKey(field));
    }
    if !menu_items.is_empty() {
        let view_entity = cx.entity();
        let danger = rush.danger;
        trailing.push(
            action_icon(
                ("account-more", idx),
                KitIcon::Ellipsis,
                format!("More for {}", account.name),
            )
            .disabled(busy || view.saving_credentials)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let mut menu = menu.min_w(px(160.0));
                for item in &menu_items {
                    let entity = view_entity.clone();
                    menu = match *item {
                        MenuItem::SignInAgain(kind, name) => menu.item(
                            PopupMenuItem::new("Sign in again").on_click(move |_, window, cx| {
                                entity.update(cx, |this, cx| {
                                    this.start_subscription_sign_in(kind, name, window, cx)
                                });
                            }),
                        ),
                        MenuItem::ReplaceKey(field) => menu.item(
                            PopupMenuItem::new("Replace key").on_click(move |_, _, cx| {
                                entity.update(cx, |this, cx| {
                                    this.connectors.panel = Some(Panel::Key(field));
                                    cx.notify();
                                });
                            }),
                        ),
                        MenuItem::RemoveKey(field) => menu.item(
                            PopupMenuItem::element(move |_, _| {
                                div().text_color(danger).child("Remove key")
                            })
                            .on_click(move |_, window, cx| {
                                entity.update(cx, |this, cx| {
                                    this.save_credential_field(field, true, Some(window), cx);
                                });
                            }),
                        ),
                    };
                }
                menu
            })
            .into_any_element(),
        );
    }

    let row = settings_row_with_leading(
        render_provider_logo(&account.logo, 20.0, cx),
        account.name.clone(),
        Some(status_line(tone, label, detail.as_deref(), false, rush)),
        None,
        trailing,
        rush,
    );
    let key = account.key.clone();
    v_flex()
        .id(("account-row", idx))
        .w_full()
        .when(expandable, |this| {
            this.cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.expanded_accounts.remove(&key) {
                        this.expanded_accounts.insert(key.clone());
                    }
                    cx.notify();
                }))
        })
        .child(row)
        .when_some(account.sub.filter(|_| expanded), |this, sub| {
            // The lines start where the account's name does: past the logo and its gap.
            this.child(render_quota_details(sub, 32.0, rush))
        })
        .into_any_element()
}

/// Services: one row per saved service key, named for what it lets bots do, with a ⋯ menu to
/// replace or remove the key.
fn render_services(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> Option<AnyElement> {
    let busy = view.saving_credentials || !view.app_state.read(cx).server_status.is_ready();
    let rows: Vec<AnyElement> = SERVICE_KEYS
        .into_iter()
        .enumerate()
        .filter(|(_, (field, ..))| view.key_saved(field))
        .map(|(idx, (field, title, service, _))| {
            let menu = key_menu(("service-more", idx), field, title, busy, rush, cx);
            settings_row_with_leading(
                render_provider_logo(field, 20.0, cx),
                title.to_owned(),
                Some(status_line(
                    DotTone::Ok,
                    "Ready",
                    Some(service),
                    false,
                    rush,
                )),
                None,
                [menu],
                rush,
            )
            .into_any_element()
        })
        .collect();
    (!rows.is_empty())
        .then(|| settings_group(Some("Services"), None, None, rows, rush).into_any_element())
}

/// The ⋯ of a saved key: Replace key opens its dialog, Remove key deletes it.
fn key_menu(
    id: impl Into<gpui::ElementId>,
    field: &'static str,
    name: &str,
    busy: bool,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let view_entity = cx.entity();
    let danger = rush.danger;
    action_icon(id, KitIcon::Ellipsis, format!("More for {name}"))
        .disabled(busy)
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            let replace = view_entity.clone();
            let remove = view_entity.clone();
            menu.min_w(px(160.0))
                .item(PopupMenuItem::new("Replace key").on_click(move |_, _, cx| {
                    replace.update(cx, |this, cx| {
                        this.connectors.panel = Some(Panel::Key(field));
                        cx.notify();
                    });
                }))
                .item(
                    PopupMenuItem::element(move |_, _| {
                        div().text_color(danger).child("Remove key")
                    })
                    .on_click(move |_, window, cx| {
                        remove.update(cx, |this, cx| {
                            this.save_credential_field(field, true, Some(window), cx);
                        });
                    }),
                )
        })
        .into_any_element()
}

#[derive(Clone, Copy)]
enum MenuItem {
    SignInAgain(&'static str, &'static str),
    ReplaceKey(&'static str),
    RemoveKey(&'static str),
}

/// Add: what can still think for the bots. On a server elsewhere, ChatGPT and Claude sign in
/// there; a coding CLI not on this computer yet says so; OpenRouter and Vercel take a key.
fn render_add(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> Option<AnyElement> {
    let state = view.app_state.read(cx);
    let remote = state.server_is_remote();
    let server_ready = state.server_status.is_ready();
    let busy = !server_ready
        || view.subscription_sign_in_busy
        || view.subscription_sign_in.as_ref().is_some_and(|s| s.busy);
    let has_provider = |provider: &str| state.subscriptions.iter().any(|s| s.provider == provider);
    let missing_plans: Vec<_> = [("openai", "ChatGPT"), ("anthropic", "Claude")]
        .into_iter()
        .filter(|(kind, _)| remote && !has_provider(kind))
        .collect();
    let missing_clis: Vec<CliProviderStatus> = match &view.cli_providers {
        Some(Ok(clis)) if !remote => clis
            .iter()
            .filter(|cli| cli.auth_state == "not_installed")
            .cloned()
            .collect(),
        _ => Vec::new(),
    };

    let mut rows: Vec<AnyElement> = Vec::new();
    for (idx, (kind, name)) in missing_plans.into_iter().enumerate() {
        let sign_in = secondary_button(("add-plan-sign-in", idx))
            .label("Sign in")
            .disabled(busy)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.start_subscription_sign_in(kind, name, window, cx)
            }));
        rows.push(
            RowView {
                id: ("add-plan", idx).into(),
                logo: logo_or_blank(kind, cx),
                title: name.to_owned(),
                tone: None,
                detail: format!("Use your {name} plan."),
                actions: vec![sign_in.into_any_element()],
                selected: false,
            }
            .render(None, rush, cx),
        );
    }
    for (idx, cli) in missing_clis.iter().enumerate() {
        rows.push(
            RowView {
                id: ("add-cli", idx).into(),
                logo: logo_or_blank(&cli.id, cx),
                title: provider_account_name(provider_of_cli(&cli.id))
                    .map_or_else(|| cli.name.clone(), str::to_owned),
                tone: None,
                detail: format!("Install {} on this computer to use it.", cli.binary),
                actions: Vec::new(),
                selected: false,
            }
            .render(None, rush, cx),
        );
    }
    for (idx, (field, name, does)) in MODEL_KEYS.into_iter().enumerate() {
        if view.key_saved(field) {
            continue;
        }
        let add = action_icon(("add-model-key", idx), KitIcon::Plus, format!("Add {name}"))
            .disabled(!server_ready)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.connectors.toggle(Panel::Key(field));
                cx.notify();
            }));
        rows.push(
            RowView {
                id: ("add-model-key-row", idx).into(),
                logo: logo_or_blank(field, cx),
                title: name.to_owned(),
                tone: None,
                detail: does.to_owned(),
                actions: vec![add.into_any_element()],
                selected: view.connectors.panel == Some(Panel::Key(field)),
            }
            .render(Some(Panel::Key(field)), rush, cx),
        );
    }
    for (idx, (field, title, service, _)) in SERVICE_KEYS.into_iter().enumerate() {
        if view.key_saved(field) {
            continue;
        }
        let add = action_icon(("add-service", idx), KitIcon::Plus, format!("Add {title}"))
            .disabled(!server_ready)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.connectors.toggle(Panel::Key(field));
                cx.notify();
            }));
        rows.push(
            RowView {
                id: ("add-service-row", idx).into(),
                logo: logo_or_blank(field, cx),
                title: title.to_owned(),
                tone: None,
                detail: format!("{service} · needs an API key"),
                actions: vec![add.into_any_element()],
                selected: view.connectors.panel == Some(Panel::Key(field)),
            }
            .render(Some(Panel::Key(field)), rush, cx),
        );
    }
    if rows.is_empty() {
        return None;
    }

    Some(section("Add", rows, None, rush))
}

/// A provider's logo at the size Add rows use, else a blank of that size.
fn logo_or_blank(id: &str, cx: &gpui::App) -> AnyElement {
    render_provider_logo(id, ROW_LOGO, cx)
        .unwrap_or_else(|| div().size(px(ROW_LOGO)).flex_shrink_0().into_any_element())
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
