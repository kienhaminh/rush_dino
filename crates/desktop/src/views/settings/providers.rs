use gpui::{
    AnyElement, Context, IntoElement, ParentElement, Styled, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{Disableable, Icon, IconName, Sizable as _, h_flex, input::Input, v_flex};
use gpui_kit_assets::IconName as KitIcon;
use serde_json::Value;

use crate::brand_logos::render_provider_logo;
use crate::models::{ProviderKind, ProviderProfileSummary};
use crate::theme::{RushTheme, TYPE_MICRO, TYPE_SECONDARY, destructive_icon_button, ghost_button};

use super::components::{
    DotTone, destructive_button, inline_feedback, neutral_chip, page_header, primary_button,
    segmented_control, settings_group, settings_row, settings_row_with_leading, soft_button,
    status_line,
};
use super::{SettingsView, count_noun};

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

    /// OpenAI and Anthropic connect only by sign-in; every other provider by API key.
    pub fn for_kind(kind: ProviderKind) -> Self {
        if provider_supports_oauth(kind) {
            Self::OAuth
        } else {
            Self::ApiKey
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

pub fn render_providers_section(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    // At most one primary per view: while the form is open its "Add profile" is the primary.
    let add_toggle_btn = if view.show_add_provider_form {
        soft_button("settings-toggle-add-provider", cx, rush).label("Cancel")
    } else {
        primary_button("settings-toggle-add-provider", cx, rush)
            .icon(IconName::Plus)
            .label("Add provider")
    }
    .on_click(cx.listener(|this, _, _, cx| {
        this.show_add_provider_form = !this.show_add_provider_form;
        this.create_profile_feedback = None;
        cx.notify();
    }));

    let mut root = v_flex().w_full().gap_6().child(
        h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .gap_4()
            .child(page_header("Providers", rush))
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

    let count_label = (!view.profiles.is_empty())
        .then(|| count_noun(view.profiles.len(), "profile", "profiles"));

    let mut rows: Vec<AnyElement> = Vec::new();

    if view.profiles.is_empty() && view.profiles_feedback.is_none() {
        rows.push(
            settings_row(
                "No profiles yet",
                None,
                None,
                std::iter::empty::<AnyElement>(),
                rush,
            )
            .into_any_element(),
        );
    }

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
                .py_3()
                .child(inline_feedback(msg, *is_err, rush))
                .into_any_element(),
        );
    }

    let trailing = h_flex()
        .items_center()
        .gap_2()
        .when_some(count_label, |this, label| {
            this.child(
                div()
                    .text_size(TYPE_MICRO)
                    .text_color(rush.text_subtle)
                    .child(label),
            )
        })
        .child(openrouter_btn)
        .child(refresh_btn)
        .into_any_element();

    settings_group(Some("Profiles"), Some(trailing), None, rows, rush)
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
    };

    let status_text = if is_oauth {
        if connected {
            "Signed in"
        } else {
            "Not signed in"
        }
    } else if connected {
        "Key saved"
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

    let server_ready = view.app_state.read(cx).server_status.is_ready();
    let deleting_this = view.deleting_profile_id.as_deref() == Some(profile.id.as_str());
    let confirming_delete = view.confirm_delete_profile_id.as_deref() == Some(profile.id.as_str());

    let mut actions: Vec<AnyElement> = Vec::new();
    if is_active {
        // The only marker of the active profile, so it stays — as plain text, not a pill.
        actions.push(neutral_chip("Active", false, rush));
    } else {
        let pid = profile.id.clone();
        let default_model = profile.default_model.clone();
        let kind = profile.provider_kind.clone();
        actions.push(
            soft_button(("profile-activate", idx), cx, rush)
                .label("Set active")
                .disabled(!server_ready || deleting_this)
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
                .label(if connected {
                    "Sign in again"
                } else {
                    "Sign in"
                })
                .disabled(!server_ready || view.oauth_busy || deleting_this)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.start_profile_oauth(&pid, cx);
                }))
                .into_any_element(),
        );
    }

    if confirming_delete {
        let pid_del = profile.id.clone();
        actions.push(
            destructive_button(("profile-delete-confirm", idx), cx, rush)
                .label(if deleting_this { "Deleting…" } else { "Delete" })
                .disabled(!server_ready || view.deleting_profile_id.is_some())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.delete_profile(&pid_del, cx);
                }))
                .into_any_element(),
        );
        actions.push(
            ghost_button(("profile-delete-cancel", idx))
                .label("Cancel")
                .disabled(deleting_this)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.cancel_delete_profile(cx);
                }))
                .into_any_element(),
        );
    } else {
        let pid_del = profile.id.clone();
        actions.push(
            destructive_icon_button(("profile-delete", idx))
                .icon(Icon::new(KitIcon::Trash))
                .tooltip("Delete profile")
                .disabled(!server_ready || view.deleting_profile_id.is_some())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.request_delete_profile(&pid_del, cx);
                }))
                .into_any_element(),
        );
    }

    settings_row_with_leading(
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
    )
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
        .label("Refresh status")
        .on_click(cx.listener(|this, _, _, cx| {
            this.refresh_oauth_status(cx);
        }));

    let dismiss_btn = ghost_button("oauth-dismiss")
        .label("Dismiss")
        .on_click(cx.listener(|this, _, _, cx| {
            this.dismiss_oauth_session(cx);
        }));

    rows.push(
        settings_row(
            session.label.clone(),
            Some(status_line(
                tone,
                oauth_status_label(&session.status),
                session.message.as_deref(),
                false,
                rush,
            )),
            Some(if session.callback_listening {
                "Finish signing in in your browser. RushDino picks up the result automatically."
                    .to_owned()
            } else {
                "Sign in in your browser, then paste the redirect URL or authorization code below."
                    .to_owned()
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
                .min_h(px(52.0))
                .py_2p5()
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

    Some(settings_group(Some("Sign-in"), None, None, rows, rush))
}

/// Form row: fixed-width `text` label (matching `settings_row`) and a flexible field.
fn form_row(label: &'static str, field: AnyElement, rush: &RushTheme) -> AnyElement {
    h_flex()
        .w_full()
        .min_h(px(52.0))
        .py_2p5()
        .items_center()
        .gap_4()
        .child(
            div()
                .w(px(120.0))
                .flex_shrink_0()
                .text_size(TYPE_SECONDARY)
                .line_height(px(18.0))
                .text_color(rush.text)
                .child(label),
        )
        .child(div().flex_1().min_w_0().child(field))
        .into_any_element()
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

    let kind_entity = cx.entity().clone();
    let kind_control = segmented_control(
        "new-profile-kind",
        &kinds,
        view.new_profile_kind,
        rush,
        move |kind, _, cx| {
            kind_entity.update(cx, |this, cx| {
                this.new_profile_kind = kind;
                this.new_profile_auth = NewProfileAuth::for_kind(kind);
                cx.notify();
            });
        },
    );

    let signs_in = provider_supports_oauth(view.new_profile_kind);
    let auth_control: AnyElement = if signs_in {
        neutral_chip("Subscription sign-in", false, rush)
    } else {
        neutral_chip("API key only", false, rush)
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
        settings_row("Provider", None, None, [kind_control], rush).into_any_element(),
        settings_row("Sign-in method", None, None, [auth_control], rush).into_any_element(),
        form_row(
            "Name",
            Input::new(&view.new_profile_name_input)
                .small()
                .into_any_element(),
            rush,
        ),
    ];

    if !signs_in {
        form_rows.push(form_row(
            "Base URL",
            Input::new(&view.new_profile_base_url_input)
                .small()
                .into_any_element(),
            rush,
        ));
    }

    if view.new_profile_auth == NewProfileAuth::ApiKey {
        form_rows.push(form_row(
            "API key",
            Input::new(&view.new_profile_key_input)
                .small()
                .mask_toggle()
                .into_any_element(),
            rush,
        ));
    }

    form_rows.push(
        h_flex()
            .w_full()
            .min_h(px(52.0))
            .py_2p5()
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

    settings_group(Some("New profile"), None, None, form_rows, rush)
}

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

    let key_defs: [(&str, &str, bool); 5] = [
        ("openrouter_api_key", "OpenRouter", profile_key_set("openrouter")),
        ("vercel_api_key", "Vercel", profile_key_set("vercel")),
        (
            "gemini_api_key",
            "Gemini",
            credential_is_set(creds, "gemini_api_key"),
        ),
        (
            "tinyfish_api_key",
            "TinyFish",
            credential_is_set(creds, "tinyfish_api_key"),
        ),
        (
            "typesafe_api_key",
            "TypeSafe",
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

        let server_ready = view.app_state.read(cx).server_status.is_ready();
        let save_btn = soft_button(("cred-save", idx), cx, rush)
            .label("Save")
            .disabled(view.saving_credentials || !server_ready)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.save_credential_field(&field_save, false, Some(window), cx);
            }));

        let mut trailing = vec![
            div()
                .w(px(208.0))
                .child(Input::new(input_state).small().mask_toggle())
                .into_any_element(),
            save_btn.into_any_element(),
        ];

        if is_set {
            trailing.push(
                destructive_button(("cred-clear", idx), cx, rush)
                    .label("Clear")
                    .disabled(view.saving_credentials || !server_ready)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.save_credential_field(&field_clear, true, Some(window), cx);
                    }))
                    .into_any_element(),
            );
        }

        rows.push(
            settings_row_with_leading(
                render_provider_logo(field, 20.0, cx),
                label,
                Some(status_line(
                    if is_set { DotTone::Ok } else { DotTone::Idle },
                    if is_set { "Saved" } else { "Not set" },
                    None,
                    false,
                    rush,
                )),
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

    settings_group(
        Some("API keys"),
        None,
        Some("Keys are stored locally and stay hidden after saving."),
        rows,
        rush,
    )
}
