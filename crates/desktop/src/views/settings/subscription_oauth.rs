//! Direct subscription sign-in: the server signs in to ChatGPT or Claude itself and keeps the
//! session, wherever it runs. The browser's result comes back by paste, or, on a server on this
//! computer that catches the redirect itself, on its own.
use super::{
    SettingsView,
    components::{DotTone, settings_group, settings_row_with_leading, status_line},
};
use crate::brand_logos::render_provider_logo;
use crate::theme::{RushTheme, action_icon, field_control_sm, row_body, secondary_button};
use gpui::{AppContext as _, Context, Entity, IntoElement, ParentElement, Styled, Window, div};
use gpui_component::{
    Disableable as _, h_flex,
    input::{Input, InputState},
    v_flex,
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
    pub(super) busy: bool,
    finished: bool,
    error: Option<String>,
    /// The server on this computer catches the browser's redirect itself, so the result arrives
    /// without a paste.
    catches_redirect: bool,
}
#[cfg(feature = "visual-snapshot")]
impl SubscriptionSignIn {
    /// A sign-in waiting in the browser, as `capture_ui` shows it.
    pub(super) fn waiting(
        label: &'static str,
        catches_redirect: bool,
        input: Entity<InputState>,
    ) -> Self {
        Self {
            profile_id: String::new(),
            session_id: String::new(),
            auth_url: String::new(),
            label,
            input: Some(input),
            busy: false,
            finished: false,
            error: None,
            catches_redirect,
        }
    }
}

#[derive(Deserialize)]
struct Profile {
    id: String,
}
#[derive(Deserialize)]
struct Start {
    session_id: String,
    auth_url: String,
    /// Whether the server listens for the provider's redirect on its own machine.
    #[serde(default)]
    callback_listening: bool,
}

#[derive(Deserialize)]
struct SignInStatus {
    /// `waiting`, `connected`, `failed` or `expired`.
    status: String,
    message: Option<String>,
}

/// How often a sign-in the server finishes on its own is checked.
const SIGN_IN_CHECK_EVERY: std::time::Duration = std::time::Duration::from_secs(2);

/// What a sign-in that ended without one says.
fn sign_in_end_copy(status: &str, message: Option<&str>) -> Option<String> {
    match status {
        "failed" => Some(
            message
                .map(str::trim)
                .filter(|m| !m.is_empty())
                .map_or_else(
                    || "Sign-in did not finish. Start sign-in again.".to_owned(),
                    |m| format!("Sign-in did not finish: {m}"),
                ),
        ),
        "expired" => Some("Sign-in timed out. Start sign-in again.".to_owned()),
        _ => None,
    }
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
        // A redirect caught on the server's machine reaches the browser only when that is
        // this computer.
        let local = !self.app_state.read(cx).server_is_remote();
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
                        let catches_redirect = local && start.callback_listening;
                        let session_id = start.session_id.clone();
                        view.subscription_sign_in = Some(SubscriptionSignIn {
                            profile_id: profile.id,
                            session_id: start.session_id,
                            auth_url: start.auth_url,
                            label,
                            input: Some(input),
                            busy: false,
                            finished: false,
                            error: None,
                            catches_redirect,
                        });
                        if catches_redirect {
                            view.check_sign_in_later(session_id, generation, cx);
                        }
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
                    Ok(_) => view.after_subscription_sign_in(profile, generation, cx),
                    Err(_) => {
                        session.error =
                            Some("Sign-in did not finish. Start sign-in again.".to_owned())
                    }
                }
            },
        );
    }
}

impl SettingsView {
    /// Checks again in a moment how a sign-in the server finishes on its own is going.
    fn check_sign_in_later(&mut self, session_id: String, generation: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SIGN_IN_CHECK_EVERY).await;
            let _ = this.update(cx, |view, cx| {
                view.check_sign_in(session_id, generation, cx);
            });
        })
        .detach();
    }

    /// Asks the server how the sign-in `session_id` ended, while it still shows and no paste
    /// is finishing it.
    fn check_sign_in(&mut self, session_id: String, generation: u64, cx: &mut Context<Self>) {
        if self.app_state.read(cx).connection_generation != generation {
            return;
        }
        let Some(session) = self
            .subscription_sign_in
            .as_ref()
            .filter(|s| s.session_id == session_id && !s.finished)
        else {
            return;
        };
        if session.busy {
            // A pasted result is being finished; look again after it.
            self.check_sign_in_later(session_id, generation, cx);
            return;
        }
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        let path = format!(
            "/api/providers/{}/connect-oauth/status?session_id={session_id}",
            session.profile_id
        );
        self.spawn_api(
            cx,
            async move { api.get::<SignInStatus>(&path).await },
            move |view, result, cx| {
                if view.app_state.read(cx).connection_generation != generation {
                    return;
                }
                let Some(session) = view
                    .subscription_sign_in
                    .as_mut()
                    .filter(|s| s.session_id == session_id && !s.finished && !s.busy)
                else {
                    return;
                };
                match result {
                    Ok(status) if status.status == "connected" => {
                        session.finished = true;
                        session.input = None;
                        let profile = session.profile_id.clone();
                        view.after_subscription_sign_in(profile, generation, cx);
                    }
                    Ok(status) => match sign_in_end_copy(&status.status, status.message.as_deref())
                    {
                        Some(error) => {
                            session.finished = true;
                            session.input = None;
                            session.error = Some(error);
                        }
                        None => view.check_sign_in_later(session_id, generation, cx),
                    },
                    // A blip on the way to the server; the sign-in may still finish.
                    Err(_) => view.check_sign_in_later(session_id, generation, cx),
                }
            },
        );
    }

    /// After a sign-in: chat, models and usage are read again. A new token has no quota sample
    /// until the server's next minute tick, so usage is read again while Providers stays open.
    fn after_subscription_sign_in(
        &mut self,
        profile: String,
        generation: u64,
        cx: &mut Context<Self>,
    ) {
        self.app_state.update(cx, |state, cx| {
            state.refresh_health(cx);
            state.force_refresh_setup_catalog(cx);
            state.refresh_usage(cx);
        });
        self.reload_all(cx);
        cx.spawn(async move |this, cx| {
            for _ in 0..8 {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(10))
                    .await;
                let pending = this.update(cx, |view, cx| {
                    let state = view.app_state.read(cx);
                    if state.connection_generation != generation
                        || state.active_section != crate::state::NavSection::Settings
                        || state.active_settings_section
                            != crate::state::SettingsSectionKind::Providers
                        || !state.subscriptions.iter().any(|sub| {
                            sub.profile_id == profile && super::usage::awaiting_usage(sub)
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
}

/// The sign-in under way on this server, while it runs or until its result is dismissed: what to
/// do in the browser, the field for the code or address it gives back, and how it ended.
pub(crate) fn render_sign_in_session(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> Option<gpui::Div> {
    let session = view.subscription_sign_in.as_ref()?;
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
    } else if session.catches_redirect {
        "Finish in your browser; RushDino picks up the result. If the last page doesn't load, paste its address here."
    } else if session.label == "ChatGPT" {
        "Finish in your browser, then copy the full address from the redirected page and paste it here."
    } else {
        "Finish in your browser, then paste the code shown by Claude here."
    };
    let tone = if session.error.is_some() {
        DotTone::Bad
    } else if session.finished {
        DotTone::Ok
    } else {
        DotTone::Live
    };
    let state = if session.error.is_some() {
        "Sign-in failed"
    } else if session.finished {
        "Signed in"
    } else {
        "Waiting for sign-in"
    };
    let mut actions = Vec::new();
    if !session.finished {
        actions.push(
            action_icon(
                "subscription-reopen",
                KitIcon::ExternalLink,
                "Open the sign-in page again",
            )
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
        action_icon(
            "subscription-dismiss",
            KitIcon::X,
            if session.finished {
                "Dismiss"
            } else {
                "Cancel sign-in"
            },
        )
        .disabled(session.busy)
        .on_click(cx.listener(|this, _, _, cx| {
            this.subscription_sign_in = None;
            cx.notify();
        }))
        .into_any_element(),
    );
    let provider = if session.label == "ChatGPT" {
        "openai"
    } else {
        "anthropic"
    };
    let mut row = v_flex().w_full().child(settings_row_with_leading(
        render_provider_logo(provider, 20.0, cx),
        session.label,
        Some(status_line(tone, state, None, false, rush)),
        Some(
            session
                .error
                .clone()
                .unwrap_or_else(|| instruction.to_owned()),
        ),
        actions,
        rush,
    ));
    // The code goes back in the sign-in's own row, under its name: one item, no rule between.
    if let Some(input) = session.input.as_ref() {
        row =
            row.child(
                row_body().child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(field_control_sm(Input::new(input))),
                        )
                        .child(
                            secondary_button("subscription-complete")
                                .label("Complete sign-in")
                                .disabled(session.busy)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.complete_subscription_sign_in(cx)
                                })),
                        ),
                ),
            );
    }
    Some(settings_group(
        Some("Sign-in"),
        None,
        None,
        [row.into_any_element()],
        rush,
    ))
}

#[cfg(test)]
mod tests {
    use super::{sign_in_end_copy, valid_auth_url};

    #[test]
    fn a_sign_in_that_ended_without_one_says_why() {
        assert_eq!(sign_in_end_copy("waiting", None), None);
        assert_eq!(sign_in_end_copy("connected", None), None);
        assert_eq!(
            sign_in_end_copy("failed", Some("state mismatch")).as_deref(),
            Some("Sign-in did not finish: state mismatch")
        );
        assert_eq!(
            sign_in_end_copy("failed", Some(" ")).as_deref(),
            Some("Sign-in did not finish. Start sign-in again.")
        );
        assert_eq!(
            sign_in_end_copy("expired", None).as_deref(),
            Some("Sign-in timed out. Start sign-in again.")
        );
    }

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
