use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement,
    Styled, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{Disableable, IconName, Sizable as _, h_flex, input::Input, v_flex};
use serde_json::Value;

use crate::brand_logos::render_provider_logo;
use crate::models::{ProviderKind, ProviderProfileSummary};
use crate::theme::{RADIUS_PILL, RushTheme, TYPE_MICRO, TYPE_SECONDARY};

use super::SettingsView;
use super::components::{
    DotTone, destructive_button, inline_feedback, neutral_chip, page_header, pill_badge,
    primary_button, segmented_control, settings_group, settings_row, settings_row_with_leading,
    soft_button, status_line,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewProfileAuth {
    ApiKey,
    OAuth,
}

impl NewProfileAuth {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ApiKey => "apikey",
            Self::OAuth => "oauth",
        }
    }
}

pub fn provider_supports_oauth(kind: ProviderKind) -> bool {
    matches!(kind, ProviderKind::OpenAI | ProviderKind::Anthropic)
}

pub fn credential_is_set(credentials: Option<&Value>, field: &str) -> bool {
    credentials
        .and_then(|c| c.get(field))
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty())
}

pub fn profile_oauth_connected(credentials: Option<&Value>, profile_id: &str) -> bool {
    let Some(profile_creds) = credentials
        .and_then(|c| c.get("profiles"))
        .and_then(|p| p.get(profile_id))
    else {
        return false;
    };
    ["access_token", "refresh_token"].iter().any(|field| {
        profile_creds
            .get(*field)
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty())
    })
}

pub fn profile_api_key_set(credentials: Option<&Value>, profile_id: &str) -> bool {
    credentials
        .and_then(|c| c.get("profiles"))
        .and_then(|p| p.get(profile_id))
        .and_then(|entry| entry.get("api_key"))
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty())
}

pub fn render_providers_section(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let add_toggle_btn = primary_button("settings-toggle-add-provider", cx, rush)
        .icon(IconName::Plus)
        .label(if view.show_add_provider_form {
            "Close"
        } else {
            "Add provider"
        })
        .on_click(cx.listener(|this, _, _, cx| {
            this.show_add_provider_form = !this.show_add_provider_form;
            this.create_profile_feedback = None;
            cx.notify();
        }));

    let mut root = v_flex().w_full().gap_6().child(
        h_flex()
            .w_full()
            .items_start()
            .justify_between()
            .gap_4()
            .child(page_header(
                "Providers",
                "Subscriptions, weekly quotas, credits, and API key credentials.",
                rush,
            ))
            .child(add_toggle_btn),
    );

    if view.show_add_provider_form {
        root = root.child(render_add_profile_group(view, rush, cx));
    }
    if let Some(oauth_card) = render_oauth_card(view, rush, cx) {
        root = root.child(oauth_card);
    }
    root = root.child(super::usage::render_subscriptions_card(view, rush, cx));
    root = root.child(render_profiles_group(view, rush, cx));
    root = root.child(render_credentials_group(view, rush, cx));

    root.into_any_element()
}

fn render_profiles_group(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> gpui::Div {
    let active_profile_id = view
        .config
        .as_ref()
        .and_then(|c| c.pointer("/chat_model_choice/profile_id"))
        .and_then(Value::as_str)
        .map(str::to_owned);

    let refresh_btn = soft_button("settings-profiles-refresh", cx, rush)
        .icon(IconName::RefreshCw)
        .label("Refresh")
        .on_click(cx.listener(|this, _, _, cx| {
            this.reload_all(cx);
        }));

    let openrouter_btn = soft_button("settings-openrouter-oauth", cx, rush)
        .icon(IconName::ExternalLink)
        .label("Connect OpenRouter")
        .disabled(view.oauth_busy || !view.app_state.read(cx).server_status.is_ready())
        .on_click(cx.listener(|this, _, _, cx| {
            this.start_openrouter_oauth(cx);
        }));

    let mut rows: Vec<AnyElement> = Vec::new();

    rows.push(
        h_flex()
            .w_full()
            .py_2()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .text_size(TYPE_MICRO)
                    .text_color(rush.text_subtle)
                    .child(format!("{} configured profile(s)", view.profiles.len())),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(openrouter_btn)
                    .child(refresh_btn),
            )
            .into_any_element(),
    );

    for (idx, profile) in view.profiles.iter().enumerate() {
        rows.push(render_profile_row(
            idx,
            profile,
            active_profile_id.as_deref() == Some(profile.id.as_str()),
            view,
            rush,
            cx,
        ));
    }

    if let Some((msg, is_err)) = view.profiles_feedback.as_ref() {
        rows.push(
            div()
                .pt_2()
                .pb_1()
                .border_t_1()
                .border_color(rush.hair)
                .child(inline_feedback(msg, *is_err, rush))
                .into_any_element(),
        );
    }

    settings_group(Some("API keys & configured profiles"), None, None, rows, rush)
}

fn render_profile_row(
    idx: usize,
    profile: &ProviderProfileSummary,
    is_active: bool,
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let is_oauth = profile.auth_method.as_deref() == Some("oauth");
    let connected = if is_oauth {
        profile_oauth_connected(view.credentials.as_ref(), &profile.id)
    } else {
        profile_api_key_set(view.credentials.as_ref(), &profile.id)
            || match profile.provider_kind.as_str() {
                "openai" => credential_is_set(view.credentials.as_ref(), "openai_api_key"),
                "anthropic" => credential_is_set(view.credentials.as_ref(), "anthropic_api_key"),
                _ => false,
            }
    };

    let status_text = if is_oauth {
        if connected { "Signed in" } else { "Not signed in" }
    } else if connected {
        "Key configured"
    } else {
        "Key missing"
    };

    let mut detail_parts = vec![profile.provider_title()];
    detail_parts.push(if is_oauth {
        "OAuth".to_owned()
    } else {
        "API key".to_owned()
    });
    if !profile.default_model.is_empty() {
        detail_parts.push(profile.default_model.clone());
    }
    if let Some(url) = profile.base_url.as_deref().filter(|u| !u.trim().is_empty()) {
        detail_parts.push(url.to_owned());
    }
    let detail_joined = detail_parts.join(" · ");

    let mut actions: Vec<AnyElement> = Vec::new();
    if is_active {
        actions.push(pill_badge(
            "Active",
            rush.accent_text,
            rush.accent_surface,
            Some(rush.accent),
        ));
    } else {
        let pid = profile.id.clone();
        let default_model = profile.default_model.clone();
        let kind = profile.provider_kind.clone();
        actions.push(
            soft_button(("profile-activate", idx), cx, rush)
                .label("Set active")
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.activate_profile(&pid, &kind, &default_model, cx);
                }))
                .into_any_element(),
        );
    }

    if is_oauth {
        let pid = profile.id.clone();
        actions.push(
            soft_button(("profile-oauth", idx), cx, rush)
                .icon(IconName::ExternalLink)
                .label(if connected { "Sign in again" } else { "Sign in" })
                .disabled(view.oauth_busy)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.start_profile_oauth(&pid, cx);
                }))
                .into_any_element(),
        );
    }

    let pid_del = profile.id.clone();
    actions.push(
        destructive_button(("profile-delete", idx), cx, rush)
            .icon(IconName::Delete)
            .tooltip("Delete profile")
            .on_click(cx.listener(move |this, _, _, cx| {
                this.delete_profile(&pid_del, cx);
            }))
            .into_any_element(),
    );

    div()
        .border_t_1()
        .border_color(rush.hair)
        .child(settings_row_with_leading(
            render_provider_logo(&profile.provider_kind, 20.0, cx),
            profile.name.clone(),
            Some(status_line(
                if connected {
                    DotTone::Ok
                } else {
                    DotTone::Idle
                },
                status_text,
                Some(detail_joined.as_str()),
                false,
                rush,
            )),
            None,
            actions,
            rush,
        ))
        .into_any_element()
}

fn render_oauth_card(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> Option<gpui::Div> {
    let session = view.oauth_session.as_ref()?;
    let mut rows: Vec<AnyElement> = Vec::new();

    let tone = match session.status.as_str() {
        "connected" => DotTone::Ok,
        "failed" | "expired" => DotTone::Bad,
        _ => DotTone::Live,
    };

    let open_again = soft_button("oauth-open-browser", cx, rush)
        .icon(IconName::ExternalLink)
        .label("Open sign-in page")
        .on_click(cx.listener(|this, _, _, cx| {
            if let Some(url) = this.oauth_session.as_ref().map(|s| s.auth_url.clone()) {
                this.app_state.update(cx, |s, _| s.open_external_url(&url));
            }
        }));

    let refresh_btn = soft_button("oauth-refresh-status", cx, rush)
        .icon(IconName::RefreshCw)
        .label("Refresh status")
        .on_click(cx.listener(|this, _, _, cx| {
            this.refresh_oauth_status(cx);
        }));

    let dismiss_btn = soft_button("oauth-dismiss", cx, rush)
        .label("Close")
        .on_click(cx.listener(|this, _, _, cx| {
            this.oauth_session = None;
            cx.notify();
        }));

    rows.push(
        settings_row(
            format!("OAuth sign-in · {}", session.label),
            Some(status_line(
                tone,
                session.status.clone(),
                session.message.as_deref(),
                false,
                rush,
            )),
            Some(if session.callback_listening {
                "Complete sign-in in your browser; RushDino will receive the callback automatically.".to_owned()
            } else {
                "Sign in in your browser, then paste the redirect URL or authorization code below.".to_owned()
            }),
            [
                open_again.into_any_element(),
                refresh_btn.into_any_element(),
                dismiss_btn.into_any_element(),
            ],
            rush,
        )
        .into_any_element(),
    );

    if !session.is_openrouter && session.status == "waiting" {
        let complete_btn = soft_button("oauth-complete-manual", cx, rush)
            .label("Complete sign-in")
            .disabled(view.oauth_busy)
            .on_click(cx.listener(|this, _, _, cx| {
                this.complete_profile_oauth(cx);
            }));

        rows.push(
            h_flex()
                .w_full()
                .py_2()
                .border_t_1()
                .border_color(rush.hair)
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(&view.oauth_redirect_input).small()),
                )
                .child(complete_btn)
                .into_any_element(),
        );
    }

    Some(settings_group(Some("OAuth Sign-In"), None, None, rows, rush))
}

fn render_add_profile_group(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> gpui::Div {
    let kinds = [
        (ProviderKind::OpenAI, "OpenAI"),
        (ProviderKind::Anthropic, "Anthropic"),
        (ProviderKind::OpenRouter, "OpenRouter"),
        (ProviderKind::OpenCode, "OpenCode"),
        (ProviderKind::Vercel, "Vercel"),
    ];

    let mut kind_pills = h_flex().flex_wrap().gap_1p5();
    for (idx, (kind, title)) in kinds.into_iter().enumerate() {
        let selected = view.new_profile_kind == kind;
        kind_pills = kind_pills.child(
            h_flex()
                .id(("new-profile-kind", idx))
                .items_center()
                .px_2p5()
                .h(px(26.0))
                .rounded(RADIUS_PILL)
                .cursor_pointer()
                .bg(if selected { rush.selection } else { rush.fill })
                .when(selected, |this| this.border_1().border_color(rush.hair2))
                .hover(|s| s.bg(rush.selection))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.new_profile_kind = kind;
                    if !provider_supports_oauth(kind) {
                        this.new_profile_auth = NewProfileAuth::ApiKey;
                    }
                    cx.notify();
                }))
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
                        .child(title),
                ),
        );
    }

    let supports_oauth = provider_supports_oauth(view.new_profile_kind);
    let view_entity = cx.entity().clone();
    let auth_control: AnyElement = if supports_oauth {
        segmented_control(
            "new-profile-auth",
            &[
                (NewProfileAuth::ApiKey, "API Key"),
                (NewProfileAuth::OAuth, "OAuth"),
            ],
            view.new_profile_auth,
            rush,
            move |auth, _, cx| {
                view_entity.update(cx, |this, cx| {
                    this.new_profile_auth = auth;
                    cx.notify();
                });
            },
        )
    } else {
        neutral_chip("API Key only", false, rush)
    };

    let add_btn = primary_button("settings-add-profile", cx, rush)
        .icon(IconName::Plus)
        .label(if view.creating_profile {
            "Adding…"
        } else {
            "Add profile"
        })
        .disabled(view.creating_profile || !view.app_state.read(cx).server_status.is_ready())
        .on_click(cx.listener(|this, _, _, cx| {
            this.create_profile(cx);
        }));

    let mut form_rows: Vec<AnyElement> = vec![
        h_flex()
            .w_full()
            .py_2p5()
            .items_center()
            .justify_between()
            .gap_3()
            .child(kind_pills)
            .child(auth_control)
            .into_any_element(),
        h_flex()
            .w_full()
            .py_2()
            .border_t_1()
            .border_color(rush.hair)
            .items_center()
            .gap_3()
            .child(
                div()
                    .w(px(120.0))
                    .text_size(TYPE_SECONDARY)
                    .text_color(rush.text_muted)
                    .child("Name"),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&view.new_profile_name_input).small()),
            )
            .into_any_element(),
        h_flex()
            .w_full()
            .py_2()
            .items_center()
            .gap_3()
            .child(
                div()
                    .w(px(120.0))
                    .text_size(TYPE_SECONDARY)
                    .text_color(rush.text_muted)
                    .child("Base URL"),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&view.new_profile_base_url_input).small()),
            )
            .into_any_element(),
    ];

    if view.new_profile_auth == NewProfileAuth::ApiKey {
        form_rows.push(
            h_flex()
                .w_full()
                .py_2()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .w(px(120.0))
                        .text_size(TYPE_SECONDARY)
                        .text_color(rush.text_muted)
                        .child("API key"),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(&view.new_profile_key_input).small().mask_toggle()),
                )
                .into_any_element(),
        );
    }

    form_rows.push(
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
                    .flex_1()
                    .min_w_0()
                    .when_some(view.create_profile_feedback.as_ref(), |this, (msg, err)| {
                        this.child(inline_feedback(msg, *err, rush))
                    }),
            )
            .child(add_btn)
            .into_any_element(),
    );

    settings_group(Some("Add Provider Profile"), None, None, form_rows, rush)
}

fn render_credentials_group(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> gpui::Div {
    let creds = view.credentials.as_ref();
    let openrouter_profile = view
        .profiles
        .iter()
        .find(|p| p.provider_kind == "openrouter");
    let openrouter_set = openrouter_profile
        .map(|p| profile_api_key_set(creds, &p.id))
        .unwrap_or(false);

    let key_defs: [(&str, &str, bool); 6] = [
        (
            "openai_api_key",
            "OpenAI API Key",
            credential_is_set(creds, "openai_api_key"),
        ),
        (
            "anthropic_api_key",
            "Anthropic API Key",
            credential_is_set(creds, "anthropic_api_key"),
        ),
        ("openrouter_api_key", "OpenRouter API Key", openrouter_set),
        (
            "gemini_api_key",
            "Gemini API Key",
            credential_is_set(creds, "gemini_api_key"),
        ),
        (
            "brave_api_key",
            "Brave Search API Key",
            credential_is_set(creds, "brave_api_key"),
        ),
        (
            "typesafe_api_key",
            "TypeSafe API Key",
            credential_is_set(creds, "typesafe_api_key"),
        ),
    ];

    let mut rows: Vec<AnyElement> = Vec::new();
    for (idx, (field, label, is_set)) in key_defs.into_iter().enumerate() {
        let Some(input_state) = view.credential_inputs.get(field) else {
            continue;
        };
        let field_save = field.to_owned();
        let field_clear = field.to_owned();

        let save_btn = soft_button(("cred-save", idx), cx, rush)
            .label("Save")
            .disabled(view.saving_credentials || !view.app_state.read(cx).server_status.is_ready())
            .on_click(cx.listener(move |this, _, window, cx| {
                this.save_credential_field(&field_save, false, Some(window), cx);
            }));

        let mut trailing = vec![
            div()
                .w(px(210.0))
                .child(Input::new(input_state).small().mask_toggle())
                .into_any_element(),
            save_btn.into_any_element(),
        ];

        if is_set {
            trailing.push(
                destructive_button(("cred-clear", idx), cx, rush)
                    .label("Clear")
                    .disabled(view.saving_credentials)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.save_credential_field(&field_clear, true, Some(window), cx);
                    }))
                    .into_any_element(),
            );
        }

        let row_el = settings_row_with_leading(
            render_provider_logo(field, 20.0, cx),
            label,
            Some(status_line(
                if is_set { DotTone::Ok } else { DotTone::Idle },
                if is_set { "Configured (***)" } else { "Not set" },
                Some(field),
                true,
                rush,
            )),
            None,
            trailing,
            rush,
        );

        rows.push(
            div()
                .when(idx > 0, |this| this.border_t_1().border_color(rush.hair))
                .child(row_el)
                .into_any_element(),
        );
    }

    if let Some((msg, is_err)) = view.credentials_feedback.as_ref() {
        rows.push(
            div()
                .pt_2()
                .pb_1()
                .border_t_1()
                .border_color(rush.hair)
                .child(inline_feedback(msg, *is_err, rush))
                .into_any_element(),
        );
    }

    settings_group(
        Some("API Keys & Credentials"),
        None,
        Some("Secrets are stored in credentials.toml and masked as *** when read via /api/credentials."),
        rows,
        rush,
    )
}
