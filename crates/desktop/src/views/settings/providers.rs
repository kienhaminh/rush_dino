//! Group server subscriptions by provider alongside model and service API keys.

use gpui::{
    Anchor, AnyElement, Context, IntoElement, ParentElement, Styled, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{Disableable, v_flex};
use gpui_kit_assets::IconName as KitIcon;
use serde_json::Value;

use crate::models::ProviderProfileSummary;
use crate::theme::logos::render_provider_logo;
use crate::theme::menu::{DropdownMenu as _, MenuItem};
use crate::theme::{ICON_TILE, RushTheme, TYPE_SECONDARY, action_icon, secondary_button};

pub(super) mod subscription_oauth;

use super::SettingsView;
use super::components::{
    DotTone, GROUP_GAP, inline_feedback, page_title_row, settings_group, settings_row,
    settings_row_with_leading, status_line,
};
use super::connectors::{Panel, ROW_LOGO, RowView, section};
use crate::theme::TypeScale as _;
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
        "Channel replies",
        "TypeSafe",
        "Helps bots decide when to reply in group chats.",
    ),
];

impl SettingsView {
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
}

pub(super) const PROVIDERS: [Provider; 2] = [
    Provider {
        kind: "openai",
        title: "OpenAI",
        subscription: "ChatGPT",
    },
    Provider {
        kind: "anthropic",
        title: "Anthropic",
        subscription: "Claude",
    },
];

#[derive(Debug, PartialEq)]
pub(crate) struct Account<'a> {
    pub key: String,
    pub name: String,
    pub logo: String,
    pub profile: Option<&'a ProviderProfileSummary>,
    pub key_field: Option<&'static str>,
}

#[derive(Debug, Default, PartialEq)]
pub(crate) struct Accounts<'a> {
    pub subscriptions: Vec<Account<'a>>,
    pub keys: Vec<Account<'a>>,
}

impl<'a> Accounts<'a> {
    pub(super) fn take_provider(&mut self, provider: Provider) -> Vec<Account<'a>> {
        self.subscriptions
            .extract_if(.., |row| {
                row.profile
                    .is_some_and(|p| p.provider_kind == provider.kind)
            })
            .collect()
    }
}

pub(crate) fn accounts<'a>(
    profiles: &'a [ProviderProfileSummary],
    saved_keys: &[&'static str],
) -> Accounts<'a> {
    let oauth_profiles: Vec<&ProviderProfileSummary> = profiles
        .iter()
        .filter(|p| p.auth_method.as_deref() == Some("oauth"))
        .collect();

    let subscriptions = oauth_profiles
        .iter()
        .copied()
        .map(|profile| Account {
            key: profile.id.clone(),
            name: match PROVIDERS.iter().find(|p| p.kind == profile.provider_kind) {
                Some(p) => {
                    let name = profile.name.trim();
                    let legacy_default = matches!(
                        (p.kind, name),
                        ("openai", "OpenAI Codex") | ("anthropic", "Claude Code")
                    );
                    if name.is_empty()
                        || name == p.subscription
                        || (legacy_default
                            && oauth_profiles
                                .iter()
                                .filter(|other| other.provider_kind == profile.provider_kind)
                                .count()
                                == 1)
                    {
                        format!("{} subscription", p.subscription)
                    } else {
                        format!("{} subscription, {name}", p.subscription)
                    }
                }
                None => profile.name.clone(),
            },
            logo: profile.provider_kind.clone(),
            profile: Some(profile),
            key_field: None,
        })
        .collect();

    let keys = MODEL_KEYS
        .into_iter()
        .filter(|(field, ..)| saved_keys.contains(field))
        .map(|(field, name, _)| Account {
            key: field.to_owned(),
            name: name.to_owned(),
            logo: field.to_owned(),
            profile: None,
            key_field: Some(field),
        })
        .collect();

    Accounts {
        subscriptions,
        keys,
    }
}

pub(crate) fn account_status(account: &Account) -> (DotTone, &'static str, Option<String>) {
    if account.key_field.is_some() {
        return (DotTone::Ok, "Ready", Some("API key".to_owned()));
    }
    let detail = account
        .profile
        .map(|p| p.default_model.trim())
        .filter(|m| !m.is_empty())
        .map(str::to_owned);
    (DotTone::Ok, "Ready", detail)
}

pub fn render_providers_section(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let server_ready = view.app_state.read(cx).server_status.is_ready();
    let refresh_btn = action_icon(
        "settings-models-refresh",
        KitIcon::RotateCw,
        if view.loading_data {
            "Refreshing providers…"
        } else {
            "Refresh providers"
        },
    )
    .loading(view.loading_data)
    .disabled(view.loading_data || !server_ready)
    .on_click(cx.listener(|this, _, _, cx| this.reload_all(cx)));

    let mut notes: Vec<AnyElement> = Vec::new();
    if let Some(note) = chat_blocker(view, cx) {
        notes.push(inline_feedback(&note, true, rush));
    }
    if let Some((message, is_error)) = &view.credentials_feedback {
        notes.push(inline_feedback(message, *is_error, rush));
    }
    let header = v_flex()
        .w_full()
        .gap_1()
        .child(page_title_row(
            "Providers",
            [crate::theme::toolbar_group([refresh_btn]).into_any_element()],
            rush,
        ))
        .child(
            div()
                .type_size(TYPE_SECONDARY)
                .text_color(rush.text_muted)
                .child("Sign in to a subscription or add a model API key for your bots."),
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
    let saved_keys: Vec<&'static str> = MODEL_KEYS
        .iter()
        .map(|(field, _, _)| *field)
        .filter(|field| view.key_saved(field))
        .collect();
    let mut list = accounts(&view.profiles, &saved_keys);

    let mut next_idx = 0;
    let mut rows_of = |accounts: &[Account], cx: &mut Context<SettingsView>| -> Vec<AnyElement> {
        accounts
            .iter()
            .map(|account| {
                next_idx += 1;
                account_row(view, next_idx - 1, account, rush, cx)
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
        let has_subscription = !accounts.is_empty();
        let add = has_subscription.then(|| {
            secondary_button(("add-subscription", idx))
                .icon(KitIcon::Plus)
                .label("Add Account")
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
                    .label("Sign In")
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
                        render_provider_logo(provider.kind, f32::from(ICON_TILE), cx),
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
                Some("Other Subscriptions"),
                None,
                None,
                rows_of(&list.subscriptions, cx),
                rush,
            )
            .into_any_element(),
        );
    }

    let keys = rows_of(&list.keys, cx);
    if !keys.is_empty() {
        groups.push(settings_group(Some("API Keys"), None, None, keys, rush).into_any_element());
    }
    groups
}

fn account_row(
    view: &SettingsView,
    idx: usize,
    account: &Account,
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
    let (tone, label, detail) = account_status(account);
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
    let busy = !view.app_state.read(cx).server_status.is_ready()
        || view.subscription_sign_in_busy
        || view.subscription_sign_in.as_ref().is_some_and(|s| s.busy);

    let sign_in_kind = account.profile.and_then(|p| {
        PROVIDERS
            .iter()
            .find(|prov| prov.kind == p.provider_kind)
            .map(|prov| (prov.kind, prov.subscription))
    });

    let mut trailing: Vec<AnyElement> = Vec::new();
    let mut menu_items: Vec<AccountAction> = Vec::new();
    if let Some((kind, name)) = sign_in_kind {
        menu_items.push(AccountAction::SignInAgain(kind, name));
    }
    if let Some(field) = account.key_field {
        menu_items.push(AccountAction::ReplaceKey(field));
        menu_items.push(AccountAction::RemoveKey(field));
    }
    if !menu_items.is_empty() {
        let view_entity = cx.entity();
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
                        AccountAction::SignInAgain(kind, name) => menu.item(
                            MenuItem::new("Sign In Again").on_click(move |_, window, cx| {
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
                        AccountAction::ReplaceKey(field) => {
                            menu.item(MenuItem::new("Replace Key").on_click(move |_, _, cx| {
                                entity.update(cx, |this, cx| {
                                    this.connectors.panel = Some(Panel::Key(field));
                                    cx.notify();
                                });
                            }))
                        }
                        AccountAction::RemoveKey(field) => {
                            menu.item(MenuItem::new("Remove Key").destructive().on_click(
                                move |_, window, cx| {
                                    entity.update(cx, |this, cx| {
                                        this.save_credential_field(field, true, Some(window), cx);
                                    });
                                },
                            ))
                        }
                    };
                }
                menu
            })
            .into_any_element(),
        );
    }

    settings_row_with_leading(
        render_provider_logo(&account.logo, f32::from(ICON_TILE), cx),
        account.name.clone(),
        Some(status_line(tone, label, detail.as_deref(), false, rush)),
        None,
        trailing,
        rush,
    )
    .into_any_element()
}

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
            let menu = key_menu(("service-more", idx), field, title, busy, cx);
            settings_row_with_leading(
                render_provider_logo(field, f32::from(ICON_TILE), cx),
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

fn key_menu(
    id: impl Into<gpui::ElementId>,
    field: &'static str,
    name: &str,
    busy: bool,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let view_entity = cx.entity();
    action_icon(id, KitIcon::Ellipsis, format!("More for {name}"))
        .disabled(busy)
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            let replace = view_entity.clone();
            let remove = view_entity.clone();
            menu.min_w(px(160.0))
                .item(MenuItem::new("Replace Key").on_click(move |_, _, cx| {
                    replace.update(cx, |this, cx| {
                        this.connectors.panel = Some(Panel::Key(field));
                        cx.notify();
                    });
                }))
                .item(
                    MenuItem::new("Remove Key")
                        .destructive()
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
enum AccountAction {
    SignInAgain(&'static str, &'static str),
    ReplaceKey(&'static str),
    RemoveKey(&'static str),
}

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
                detail: format!("{service}, needs an API key"),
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
