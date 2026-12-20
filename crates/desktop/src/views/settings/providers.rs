//! Group server subscriptions and coding CLIs by provider. Each has its own
//! sign-in and usage reading. Model and service API keys remain separate.

use gpui::{
    Anchor, AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement,
    StatefulInteractiveElement as _, Styled, div, prelude::FluentBuilder as _, px,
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

pub(super) mod cli_install;
pub(super) mod subscription_oauth;

use super::SettingsView;
use super::components::{
    DotTone, GROUP_GAP, inline_feedback, page_title_row, settings_group, settings_row,
    settings_row_with_leading, status_line,
};
use super::connectors::{Panel, ROW_LOGO, RowView, section};
use super::usage::{
    awaiting_usage, headline_window, plan_label, quota_meter, render_quota_details,
};
use crate::theme::TypeScale as _;
use cli_install::CliDialog;
use subscription_oauth::SignInTarget;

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

#[derive(Clone, Copy)]
pub(super) struct Provider {
    pub(super) kind: &'static str,
    title: &'static str,
    pub(super) subscription: &'static str,
    cli: &'static str,
    cli_name: &'static str,
}

pub(super) const PROVIDERS: [Provider; 2] = [
    Provider {
        kind: "openai",
        title: "OpenAI",
        subscription: "ChatGPT",
        cli: "codex",
        cli_name: "Codex CLI",
    },
    Provider {
        kind: "anthropic",
        title: "Anthropic",
        subscription: "Claude",
        cli: "claude",
        cli_name: "Claude Code CLI",
    },
];

/// Whether a usage reading is a coding CLI's own (`cli:<id>`), read through that CLI, rather
/// than a subscription RushDino signed in to.
pub(crate) fn is_cli_reading(sub: &SubscriptionMetrics) -> bool {
    sub.profile_id.starts_with("cli:")
}

/// One row the bots can think with: a subscription, a coding CLI or a model API key.
#[derive(Debug, PartialEq)]
pub(crate) struct Account<'a> {
    /// Stays the same across reloads: the subscription's profile, `cli:<id>`, or the key's field.
    pub key: String,
    pub name: String,
    /// What [`render_provider_logo`] draws.
    pub logo: String,
    /// A subscription's usage, or a CLI's own `cli:<id>` reading.
    pub sub: Option<&'a SubscriptionMetrics>,
    pub cli: Option<&'a CliProviderStatus>,
    /// A model API key, by its credentials field.
    pub key_field: Option<&'static str>,
}

/// Keep sources distinct until rendering, so each row retains its own usage and actions.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Accounts<'a> {
    pub subscriptions: Vec<Account<'a>>,
    pub clis: Vec<Account<'a>>,
    pub keys: Vec<Account<'a>>,
}

impl<'a> Accounts<'a> {
    /// Direct profiles first. The CLI is matched by id even if the only data is a usage record.
    pub(super) fn take_provider(&mut self, provider: Provider) -> Vec<Account<'a>> {
        let mut rows: Vec<_> = self
            .subscriptions
            .extract_if(.., |row| {
                row.subscription()
                    .is_some_and(|sub| sub.provider == provider.kind)
            })
            .collect();
        let cli_key = format!("cli:{}", provider.cli);
        for mut row in self.clis.extract_if(.., |row| row.key == cli_key) {
            row.name = provider.cli_name.to_owned();
            rows.push(row);
        }
        rows
    }
}

pub(crate) fn accounts<'a>(
    subs: &'a [SubscriptionMetrics],
    clis: &'a [CliProviderStatus],
    saved_keys: &[&'static str],
) -> Accounts<'a> {
    let (readings, plans): (Vec<&SubscriptionMetrics>, Vec<&SubscriptionMetrics>) =
        subs.iter().partition(|sub| is_cli_reading(sub));

    let subscriptions = plans
        .iter()
        .copied()
        .map(|sub| Account {
            key: sub.profile_id.clone(),
            name: match PROVIDERS.iter().find(|p| p.kind == sub.provider) {
                Some(p) => {
                    let name = sub.profile_name.trim();
                    let legacy_default = matches!(
                        (p.kind, name),
                        ("openai", "OpenAI Codex") | ("anthropic", "Claude Code")
                    );
                    if name.is_empty()
                        || name == p.subscription
                        || (legacy_default
                            && plans
                                .iter()
                                .filter(|other| other.provider == sub.provider)
                                .count()
                                == 1)
                    {
                        format!("{} subscription", p.subscription)
                    } else {
                        format!("{} subscription · {name}", p.subscription)
                    }
                }
                None => sub.profile_name.clone(),
            },
            logo: sub.provider.clone(),
            sub: Some(sub),
            cli: None,
            key_field: None,
        })
        .collect();

    let mut cli_rows: Vec<Account<'a>> = clis
        .iter()
        .map(|cli| {
            let own = format!("cli:{}", cli.id);
            Account {
                sub: readings.iter().copied().find(|sub| sub.profile_id == own),
                key: own,
                name: cli.name.clone(),
                logo: cli.id.clone(),
                cli: Some(cli),
                key_field: None,
            }
        })
        .collect();
    for reading in readings {
        if !cli_rows.iter().any(|row| row.key == reading.profile_id) {
            cli_rows.push(Account {
                key: reading.profile_id.clone(),
                name: reading.profile_name.clone(),
                logo: reading.profile_id.trim_start_matches("cli:").to_owned(),
                sub: Some(reading),
                cli: None,
                key_field: None,
            });
        }
    }

    let keys = MODEL_KEYS
        .into_iter()
        .filter(|(field, ..)| saved_keys.contains(field))
        .map(|(field, name, _)| Account {
            key: field.to_owned(),
            name: name.to_owned(),
            logo: field.to_owned(),
            sub: None,
            cli: None,
            key_field: Some(field),
        })
        .collect();

    Accounts {
        subscriptions,
        clis: cli_rows,
        keys,
    }
}

/// A row's state line. A CLI's state is whether it is installed, then its own sign-in; a
/// subscription's is RushDino's. Ready comes with the plan and anything odd about its usage; the
/// CLI's version is a detail for `developer_mode`. `remote`: the CLIs are on the server's
/// machine, not this computer.
pub(crate) fn account_status(
    account: &Account,
    developer_mode: bool,
    remote: bool,
) -> (DotTone, &'static str, Option<String>) {
    if account.key_field.is_some() {
        return (DotTone::Ok, "Ready", Some("API key".to_owned()));
    }
    let terminal = if remote {
        "in a terminal on the server"
    } else {
        "in a terminal on the local server"
    };
    match account.cli {
        // Install (with its official script) and a command to copy carry the how-to; without
        // them the server cannot install it (Windows), so say where to do it.
        Some(cli) if cli.auth_state == "not_installed" => {
            let how = cli
                .install_command
                .is_none()
                .then(|| format!("Install `{}` {terminal}", cli.binary));
            return (DotTone::Idle, "Not installed", how);
        }
        Some(cli) if cli.auth_state == "needs_login" => {
            return (DotTone::Idle, "Signed out", None);
        }
        Some(cli) if cli.auth_state != "ready" => {
            return (DotTone::Bad, "Check failed", cli.note.clone());
        }
        None if account.sub.is_some_and(|sub| sub.status == "disconnected") => {
            return (DotTone::Attention, "Sign in required", None);
        }
        _ => {}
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
    // Looks for the CLIs where the server runs and reads usage again.
    let refresh_btn = action_icon(
        "settings-models-refresh",
        KitIcon::RotateCw,
        if view.cli_providers_loading {
            "Checking accounts…"
        } else {
            "Check accounts and usage again"
        },
    )
    .loading(view.cli_providers_loading)
    .disabled(view.cli_providers_loading || !server_ready)
    .on_click(cx.listener(|this, _, _, cx| this.refresh_models(true, cx)));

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
                .type_size(TYPE_SECONDARY)
                .text_color(rush.text_muted)
                .child("Auto prefers a subscription. CLIs use their own sign-in on the connected server."),
        )
        .when(!notes.is_empty(), |this| {
            this.child(v_flex().pt_2().gap_1().children(notes))
        });
    let mut root = v_flex().w_full().gap(GROUP_GAP).child(header);

    if let Some(oauth_card) = render_oauth_card(view, rush, cx) {
        root = root.child(oauth_card);
    }
    root = root.children(render_accounts(view, rush, cx));
    if let Some(services) = render_services(view, rush, cx) {
        root = root.child(services);
    }
    if let Some(add) = render_add(view, rush, cx) {
        root = root.child(add);
    }
    root.into_any_element()
}

fn render_accounts(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> Vec<AnyElement> {
    let state = view.app_state.read(cx);
    let subs = state.subscriptions.clone();
    let remote = state.server_is_remote();
    let developer_mode = state.developer_mode;
    let clis: Vec<CliProviderStatus> = match &view.cli_providers {
        Some(Ok(clis)) => clis.clone(),
        _ => Vec::new(),
    };
    let saved_keys: Vec<&'static str> = MODEL_KEYS
        .iter()
        .map(|(field, _, _)| *field)
        .filter(|field| view.key_saved(field))
        .collect();
    let mut list = accounts(&subs, &clis, &saved_keys);

    // Row ids run on across the groups, so no two rows share one.
    let mut next_idx = 0;
    let mut rows_of = |accounts: &[Account], cx: &mut Context<SettingsView>| -> Vec<AnyElement> {
        accounts
            .iter()
            .map(|account| {
                next_idx += 1;
                account_row(
                    view,
                    next_idx - 1,
                    account,
                    developer_mode,
                    remote,
                    rush,
                    cx,
                )
            })
            .collect()
    };

    let mut groups: Vec<AnyElement> = Vec::new();
    let busy = !state.server_status.is_ready()
        || view.subscription_sign_in_busy
        || view.subscription_sign_in.as_ref().is_some_and(|s| s.busy);
    for (idx, provider) in PROVIDERS.into_iter().enumerate() {
        let accounts = list.take_provider(provider);
        let mut rows = Vec::new();
        let has_subscription = accounts.iter().any(|row| row.subscription().is_some());
        let add = has_subscription.then(|| {
            secondary_button(("add-subscription", idx))
                .icon(KitIcon::Plus)
                .label("Add account")
                .disabled(busy || view.subscription_pending())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_add_subscription(provider, window, cx)
                }))
                .into_any_element()
        });
        let inline_sign_in = view.subscription_sign_in.as_ref().filter(|s| {
            s.provider_kind() == provider.kind
                && !accounts.iter().any(|a| s.matches_profile(&a.key))
        });
        if !has_subscription {
            if let Some(session) = inline_sign_in {
                rows.push(subscription_oauth::render_sign_in_row(
                    session,
                    format!("{} subscription", provider.subscription),
                    rush,
                    cx,
                ));
            } else {
                let sign_in = secondary_button(("add-plan-sign-in", idx))
                    .label("Sign in")
                    .disabled(busy)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.start_subscription_sign_in(
                            provider.kind,
                            provider.subscription,
                            SignInTarget::First,
                            window,
                            cx,
                        )
                    }));
                rows.push(
                    settings_row_with_leading(
                        render_provider_logo(provider.kind, 20.0, cx),
                        format!("{} subscription", provider.subscription),
                        None,
                        None,
                        [sign_in.into_any_element()],
                        rush,
                    )
                    .into_any_element(),
                );
            }
        }
        rows.extend(rows_of(&accounts, cx));
        if has_subscription && let Some(session) = inline_sign_in {
            rows.push(subscription_oauth::render_sign_in_row(
                session,
                format!("{} subscription", provider.subscription),
                rush,
                cx,
            ));
        }
        groups.push(settings_group(Some(provider.title), add, None, rows, rush).into_any_element());
    }
    if !list.subscriptions.is_empty() {
        groups.push(
            settings_group(
                Some("Other subscriptions"),
                None,
                None,
                rows_of(&list.subscriptions, cx),
                rush,
            )
            .into_any_element(),
        );
    }

    let mut cli_rows: Vec<AnyElement> = Vec::new();
    match &view.cli_providers {
        None => cli_rows.push(
            div()
                .py_3()
                .child(crate::theme::loading_line("Checking server CLIs…", rush))
                .into_any_element(),
        ),
        Some(Err(err)) => cli_rows.push(
            div()
                .py_3()
                .child(crate::theme::section_error(
                    &crate::theme::plain_reason(err),
                    crate::theme::retry_button("providers-clis-retry").on_click(
                        cx.listener(|this, _, _, cx| this.refresh_cli_providers_and_usage(cx)),
                    ),
                    rush,
                ))
                .into_any_element(),
        ),
        _ => {}
    }
    cli_rows.extend(rows_of(&list.clis, cx));
    if !cli_rows.is_empty() {
        groups.push(
            settings_group(Some("Server CLIs"), None, None, cli_rows, rush).into_any_element(),
        );
    }

    let keys = rows_of(&list.keys, cx);
    if !keys.is_empty() {
        groups.push(settings_group(Some("API keys"), None, None, keys, rush).into_any_element());
    }
    groups
}

impl Account<'_> {
    pub(super) fn subscription(&self) -> Option<&SubscriptionMetrics> {
        self.sub.filter(|sub| !is_cli_reading(sub))
    }
}

fn account_row(
    view: &SettingsView,
    idx: usize,
    account: &Account,
    developer_mode: bool,
    remote: bool,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    if let Some(session) = view
        .subscription_sign_in
        .as_ref()
        .filter(|s| s.matches_profile(&account.key))
    {
        return subscription_oauth::render_sign_in_row(session, account.name.clone(), rush, cx);
    }
    // A CLI's own install, while it runs or after it failed, speaks for its row.
    let install = account
        .cli
        .and_then(|cli| cli_install::row_install(view.cli_install.as_ref(), cli));
    let installing = install.is_some_and(cli_install::CliInstall::busy);
    // While its installer runs, a CLI keeps its install button even once the binary shows up.
    let not_installed = account
        .cli
        .filter(|cli| cli.auth_state == "not_installed" || installing);
    let (tone, label, detail) = install
        .and_then(cli_install::install_status)
        .unwrap_or_else(|| account_status(account, developer_mode, remote));
    let health = view.app_state.read(cx).health.as_ref();
    let label = if label == "Ready"
        && health.is_some_and(|h| {
            h.chat_ready == Some(true)
                && h.effective_profile_id.as_deref() == Some(account.key.as_str())
        }) {
        "Server default"
    } else {
        label
    };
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

    // A subscription that lost its sign-in signs in again from here, wherever the server runs.
    // A CLI's reading never does: the CLI signs in on its own.
    let sign_in_kind = account.subscription().and_then(|sub| {
        PROVIDERS
            .iter()
            .find(|p| p.kind == sub.provider)
            .map(|p| (p.kind, p.subscription))
    });
    let signed_out = account.sub.is_some_and(|sub| sub.status == "disconnected");
    if let Some((kind, name)) = sign_in_kind
        && signed_out
    {
        let profile = account.key.clone();
        trailing.push(
            secondary_button(("account-sign-in", idx))
                .label("Sign in")
                .disabled(busy)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.start_subscription_sign_in(
                        kind,
                        name,
                        SignInTarget::Reconnect(profile.clone()),
                        window,
                        cx,
                    )
                }))
                .into_any_element(),
        );
    }
    // A CLI not installed yet: Install… asks first (what runs, from where, where), then runs
    // the official script where the server runs; a failed install tries again at once. Without
    // a script to run (a Windows server), the vendor's guide. One install at a time.
    if let Some(cli) = not_installed {
        let other_installing = view
            .cli_install
            .as_ref()
            .is_some_and(|other| other.busy() && other.cli != cli.id);
        let failed = install.is_some_and(|install| install.state == "failed");
        let id = cli.id.clone();
        if cli.install_command.is_some() {
            trailing.push(
                secondary_button(("account-install", idx))
                    .label(if failed { "Try again" } else { "Install…" })
                    .loading(installing)
                    .disabled(busy || installing || other_installing)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if failed {
                            this.start_cli_install(id.clone(), cx);
                        } else {
                            this.open_cli_dialog(CliDialog::Install(id.clone()), cx);
                        }
                    }))
                    .into_any_element(),
            );
        } else if let Some(url) = cli.install_guide.clone() {
            trailing.push(
                action_icon(
                    ("account-install-guide", idx),
                    KitIcon::ExternalLink,
                    format!("How to install {}", cli.name),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.app_state.update(cx, |s, _| s.open_external_url(&url));
                }))
                .into_any_element(),
            );
        }
    }
    // A CLI keeps its own sign-in: Sign in… shows the command to run in a terminal and checks
    // again after.
    if let Some(cli) = account
        .cli
        .filter(|cli| cli.auth_state == "needs_login" && !installing)
    {
        let id = cli.id.clone();
        trailing.push(
            secondary_button(("account-cli-sign-in", idx))
                .label("Sign in…")
                .disabled(busy)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open_cli_dialog(CliDialog::SignIn(id.clone()), cx)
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
            .size(crate::theme::ICON_MD)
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
        let profile_id = account.key.clone();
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
                    let profile = profile_id.clone();
                    menu = match *item {
                        MenuItem::SignInAgain(kind, name) => menu.item(
                            PopupMenuItem::new("Sign in again").on_click(move |_, window, cx| {
                                entity.update(cx, |this, cx| {
                                    this.start_subscription_sign_in(
                                        kind,
                                        name,
                                        SignInTarget::Reconnect(profile.clone()),
                                        window,
                                        cx,
                                    )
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

    // Setup actions explain unused CLIs. Keep progress, failures and manual instructions visible.
    let setup_only = install.is_none()
        && account.cli.is_some_and(|cli| {
            cli.auth_state == "needs_login"
                || (cli.auth_state == "not_installed" && cli.install_command.is_some())
        });
    let row = settings_row_with_leading(
        render_provider_logo(&account.logo, 20.0, cx),
        account.name.clone(),
        (!setup_only).then(|| status_line(tone, label, detail.as_deref(), false, rush)),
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
            this.child(render_quota_details(sub, rush))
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

/// Add a model or service key.
fn render_add(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> Option<AnyElement> {
    let state = view.app_state.read(cx);
    let server_ready = state.server_status.is_ready();
    let mut rows: Vec<AnyElement> = Vec::new();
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
