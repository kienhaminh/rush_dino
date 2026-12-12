//! Direct subscription sign-in for the connected remote server.
use super::{
    SettingsView,
    components::{
        DotTone, settings_group, settings_row, settings_row_with_leading, soft_button, status_line,
    },
};
use crate::brand_logos::render_provider_logo;
use crate::models::SubscriptionMetrics;
use crate::theme::{RushTheme, action_icon, field_control_sm};
use gpui::{
    AnyElement, AppContext as _, Context, Entity, IntoElement, ParentElement, Styled, Window, div,
};
use gpui_component::{
    Disableable as _,
    input::{Input, InputState},
};
use gpui_kit_assets::IconName as KitIcon;
use serde::Deserialize;
use serde_json::{Value, json};

pub(crate) struct SubscriptionSignIn {
    profile_id: String,
    session_id: String,
    auth_url: String,
    label: &'static str,
    input: Option<Entity<InputState>>,
    busy: bool,
    finished: bool,
    error: Option<String>,
}
#[derive(Deserialize)]
struct Profile {
    id: String,
}
#[derive(Deserialize)]
struct Start {
    session_id: String,
    auth_url: String,
}

fn valid_auth_url(kind: &str, raw: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(raw) else {
        return false;
    };
    let host = match kind {
        "openai" => "auth.openai.com",
        "anthropic" => "claude.ai",
        _ => return false,
    };
    let expected = format!("https://{host}/oauth/authorize");
    (raw == expected
        || raw
            .strip_prefix(&expected)
            .is_some_and(|rest| rest.starts_with('?')))
        && url.scheme() == "https"
        && url.host_str() == Some(host)
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.path() == "/oauth/authorize"
        && url.fragment().is_none()
}

impl SettingsView {
    pub(crate) fn start_subscription_sign_in(
        &mut self,
        kind: &'static str,
        label: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.subscription_sign_in_busy {
            return;
        }
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        let generation = self.last_connection_generation;
        self.subscription_sign_in_busy = true;
        self.subscription_sign_in = None;
        self.cli_providers_feedback = None;
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(if kind == "openai" {
                "Paste the full redirected URL"
            } else {
                "Paste the code from Claude"
            })
        });
        self.spawn_api(
            cx,
            async move {
                let profile: Profile = api
                    .post_json(
                        &format!("/api/providers/subscriptions/{kind}/profile"),
                        Some(&json!({})),
                    )
                    .await?;
                let start: Start = api
                    .post_json(
                        &format!("/api/providers/{}/connect-oauth/start", profile.id),
                        Some(&json!({})),
                    )
                    .await?;
                Ok::<_, crate::client::ApiError>((profile, start))
            },
            move |view, result, cx| {
                if view.app_state.read(cx).connection_generation != generation {
                    return;
                }
                view.subscription_sign_in_busy = false;
                match result {
                    Ok((profile, start)) => {
                        if !valid_auth_url(kind, &start.auth_url) {
                            view.cli_providers_feedback = Some(("The server returned an invalid sign-in address. Try again or check the server.".to_owned(), true));
                            return;
                        }
                        view.app_state
                            .update(cx, |state, _| state.open_external_url(&start.auth_url));
                        view.subscription_sign_in = Some(SubscriptionSignIn {
                            profile_id: profile.id,
                            session_id: start.session_id,
                            auth_url: start.auth_url,
                            label,
                            input: Some(input),
                            busy: false,
                            finished: false,
                            error: None,
                        });
                    }
                    Err(_) => view.cli_providers_feedback = Some(("Could not start sign-in. Check the server and try again.".to_owned(), true)),
                }
            },
        );
    }
    pub(crate) fn complete_subscription_sign_in(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.subscription_sign_in.as_mut() else {
            return;
        };
        if session.busy || session.finished {
            return;
        }
        let Some(input) = session.input.as_ref() else {
            return;
        };
        let redirect = input.read(cx).value().trim().to_owned();
        if redirect.is_empty() {
            session.error = Some("Paste the sign-in result first.".to_owned());
            cx.notify();
            return;
        }
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        let generation = self.last_connection_generation;
        let session_id = session.session_id.clone();
        let expected_session = session_id.clone();
        let profile_id = session.profile_id.clone();
        let profile = profile_id.clone();
        session.busy = true;
        session.error = None;
        self.spawn_api(
            cx,
            async move {
                api.post_json::<Value>(
                    &format!("/api/providers/{profile_id}/connect-oauth/complete"),
                    Some(&json!({"session_id": session_id, "redirect_url": redirect})),
                )
                .await
            },
            move |view, result, cx| {
                if view.app_state.read(cx).connection_generation != generation {
                    return;
                }
                let Some(session) = view
                    .subscription_sign_in
                    .as_mut()
                    .filter(|s| s.session_id == expected_session)
                else {
                    return;
                };
                session.busy = false;
                session.finished = true;
                session.input = None;
                match result {
                    Ok(_) => {
                        view.app_state.update(cx, |state, cx| {
                            state.refresh_health(cx);
                            state.force_refresh_setup_catalog(cx);
                            state.refresh_usage(cx);
                        });
                        view.reload_all(cx);
                        // A new token has no quota sample until the server's next minute tick.

                        cx.spawn(async move |this, cx| {
                            for _ in 0..8 {
                                cx.background_executor()
                                    .timer(std::time::Duration::from_secs(10))
                                    .await;
                                let pending = this.update(cx, |view, cx| {
                                    let state = view.app_state.read(cx);
                                    if state.connection_generation != generation
                                        || state.active_section
                                            != crate::state::NavSection::Settings
                                        || state.active_settings_section
                                            != crate::state::SettingsSectionKind::Providers
                                        || !state.subscriptions.iter().any(|sub| {
                                            sub.profile_id == profile
                                                && super::usage::awaiting_usage(sub)
                                        })
                                    {
                                        return false;
                                    }
                                    view.app_state.update(cx, |s, cx| s.refresh_usage(cx));
                                    true
                                });
                                if !matches!(pending, Ok(true)) {
                                    break;
                                }
                            }
                        })
                        .detach();
                    }
                    Err(_) => {
                        session.error =
                            Some("Sign-in did not finish. Start sign-in again.".to_owned())
                    }
                }
            },
        );
    }
}

/// Whether the server already has this provider's subscription: signed in while one of its
/// plans still works, sign-in needed when every one lost its sign-in, `None` before any.
pub(crate) fn subscription_row_state(
    subscriptions: &[SubscriptionMetrics],
    provider: &str,
) -> Option<(DotTone, &'static str)> {
    let mut plans = subscriptions.iter().filter(|s| s.provider == provider);
    let first = plans.next()?;
    if std::iter::once(first)
        .chain(plans)
        .any(|s| s.status != "disconnected")
    {
        Some((DotTone::Ok, "Signed in"))
    } else {
        Some((DotTone::Live, "Sign in required"))
    }
}

pub(crate) fn render_subscription_connections(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> gpui::Div {
    let ready = view.app_state.read(cx).server_status.is_ready();
    let states: Vec<_> = ["openai", "anthropic"]
        .into_iter()
        .map(|kind| subscription_row_state(&view.app_state.read(cx).subscriptions, kind))
        .collect();
    let busy = !ready
        || view.subscription_sign_in_busy
        || view.subscription_sign_in.as_ref().is_some_and(|s| s.busy);
    let mut rows: Vec<AnyElement> = [("openai", "ChatGPT"), ("anthropic", "Claude")]
        .into_iter()
        .zip(states)
        .enumerate()
        .map(|(index, ((kind, label), state))| {
            // Signed in: the row says so and signing in again is a quiet icon.
            let action = if matches!(state, Some((DotTone::Ok, _))) {
                action_icon(
                    ("subscription-sign-in", index),
                    KitIcon::LogIn,
                    format!("Sign in to {label} again"),
                )
                .disabled(busy)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.start_subscription_sign_in(kind, label, window, cx)
                }))
                .into_any_element()
            } else {
                soft_button(("subscription-sign-in", index), cx, rush)
                    .label("Sign in")
                    .disabled(busy)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.start_subscription_sign_in(kind, label, window, cx)
                    }))
                    .into_any_element()
            };
            settings_row_with_leading(
                render_provider_logo(kind, 20.0, cx),
                label,
                state.map(|(tone, text)| status_line(tone, text, None, false, rush)),
                None,
                [action],
                rush,
            )
            .into_any_element()
        })
        .collect();
    if let Some((error, _)) = view.cli_providers_feedback.as_ref() {
        rows.push(
            settings_row(
                "Sign-in failed",
                None,
                Some(error.clone()),
                std::iter::empty::<AnyElement>(),
                rush,
            )
            .into_any_element(),
        );
    }
    if let Some(session) = &view.subscription_sign_in {
        let instruction = if session.finished {
            if session.error.is_some() {
                "Sign-in did not finish."
            } else {
                match view
                    .app_state
                    .read(cx)
                    .health
                    .as_ref()
                    .and_then(|health| health.chat_ready)
                {
                    Some(false) => "Signed in, but chat still can't start. See the note above.",
                    _ => "Signed in on this server.",
                }
            }
        } else if session.label == "ChatGPT" {
            "Finish in your browser, then copy the full address from the redirected page and paste it here."
        } else {
            "Finish in your browser, then paste the code shown by Claude here."
        };
        let mut actions = Vec::new();
        if !session.finished {
            actions.push(
                soft_button("subscription-reopen", cx, rush)
                    .label("Open sign-in page")
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(session) = &this.subscription_sign_in {
                            let url = session.auth_url.clone();
                            this.app_state
                                .update(cx, |state, _| state.open_external_url(&url));
                        }
                    }))
                    .into_any_element(),
            );
        }
        actions.push(
            soft_button("subscription-dismiss", cx, rush)
                .label(if session.finished {
                    "Dismiss"
                } else {
                    "Cancel"
                })
                .disabled(session.busy)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.subscription_sign_in = None;
                    cx.notify();
                }))
                .into_any_element(),
        );
        rows.push(
            settings_row(
                format!("{} sign-in", session.label),
                None,
                Some(
                    session
                        .error
                        .clone()
                        .unwrap_or_else(|| instruction.to_owned()),
                ),
                actions,
                rush,
            )
            .into_any_element(),
        );
        if let Some(input) = session.input.as_ref() {
            rows.push(
                div()
                    .pb_3()
                    .child(field_control_sm(Input::new(input)))
                    .child(
                        soft_button("subscription-complete", cx, rush)
                            .label("Complete sign-in")
                            .disabled(session.busy)
                            .on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.complete_subscription_sign_in(cx)
                                }),
                            )
                            .into_any_element(),
                    )
                    .into_any_element(),
            );
        }
    }
    settings_group(
        Some("Connect a subscription"),
        None,
        Some("Sign in to use your subscription on this server."),
        rows,
        rush,
    )
}

#[cfg(test)]
mod tests {
    use super::valid_auth_url;

    #[test]
    fn opens_only_the_selected_providers_authorization_endpoint() {
        assert!(valid_auth_url(
            "openai",
            "https://auth.openai.com/oauth/authorize?state=abc"
        ));
        assert!(valid_auth_url(
            "anthropic",
            "https://claude.ai/oauth/authorize?state=abc"
        ));
        for url in [
            "https://auth.openai.com:443/oauth/authorize",
            "https://auth.openai.com@evil.test/oauth/authorize",
            "https://auth.openai.com.evil.test/oauth/authorize",
            "http://auth.openai.com/oauth/authorize",
            "https://auth.openai.com/oauth/authorize/other",
            "https://claude.ai/oauth/authorize",
        ] {
            assert!(!valid_auth_url("openai", url));
        }
    }
}
