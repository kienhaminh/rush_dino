mod components;
mod connectors;
mod general;
mod providers;
mod security;
#[cfg(feature = "visual-snapshot")]
pub mod snapshot;
mod usage;

#[cfg(test)]
mod connectors_tests;
#[cfg(test)]
mod security_tests;
#[cfg(test)]
mod settings_tests;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AppContext as _, Context, Entity, InteractiveElement, IntoElement, ParentElement, Render,
    StatefulInteractiveElement, Styled, Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{Icon, IconName, h_flex, input::InputState, scroll::ScrollableElement as _, v_flex};
use gpui_kit_assets::IconName as KitIcon;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::client::ApiClient;
use crate::models::{ProviderKind, ProviderProfileSummary};
use crate::state::{AppState, SettingsSectionKind};
use crate::theme::{ActiveRushTheme, RADIUS_MD, TYPE_BODY, TYPE_MICRO, TYPE_SECONDARY};

use self::providers::NewProfileAuth;

/// "1 profile" / "3 profiles": counts in copy never use "(s)".
pub(crate) fn count_noun(count: usize, singular: &str, plural: &str) -> String {
    format!("{count} {}", if count == 1 { singular } else { plural })
}

/// Model key rows in the API keys block, saved on that provider's profile:
/// `(provider_kind, profile name)`.
pub(crate) fn profile_key_provider(field: &str) -> Option<(&'static str, &'static str)> {
    match field {
        "openrouter_api_key" => Some(("openrouter", "OpenRouter")),
        "vercel_api_key" => Some(("vercel", "Vercel")),
        _ => None,
    }
}

#[derive(Debug, Clone)]
pub struct OAuthSessionState {
    pub profile_id: Option<String>,
    pub label: String,
    pub session_id: String,
    pub auth_url: String,
    pub callback_listening: bool,
    pub is_openrouter: bool,
    pub status: String,
    pub message: Option<String>,
}

#[derive(Debug, Deserialize)]
struct StartProfileOAuthResponse {
    session_id: String,
    auth_url: String,
    callback_listening: bool,
}

#[derive(Debug, Deserialize)]
struct ProfileOAuthStatusResponse {
    status: String,
    #[serde(default)]
    message: Option<String>,
}

#[derive(Debug, Deserialize)]
struct StartOpenRouterResponse {
    session_id: String,
    auth_url: String,
}

pub struct SettingsView {
    pub(crate) app_state: Entity<AppState>,
    pub(crate) show_add_provider_form: bool,

    pub(crate) config: Option<Value>,
    pub(crate) credentials: Option<Value>,
    pub(crate) profiles: Vec<ProviderProfileSummary>,
    pub(crate) loading_data: bool,
    /// Why the last `/api/config` load failed, shown instead of a guessed value.
    pub(crate) config_error: Option<String>,

    // General -> Connectors (`None` until the first load)
    pub(crate) connectors: Option<Result<Vec<connectors::Connector>, String>>,
    pub(crate) connectors_loading: bool,

    // Security
    pub(crate) security_saving: bool,
    pub(crate) security_error: Option<String>,

    // General -> Default model
    pub(crate) selected_default_profile_id: Option<String>,
    pub(crate) default_model_input: Entity<InputState>,
    pub(crate) pending_default_model_sync: Option<String>,
    pub(crate) saving_config: bool,
    pub(crate) config_feedback: Option<(String, bool)>,

    // Providers -> Profiles & Add profile
    pub(crate) profiles_feedback: Option<(String, bool)>,
    pub(crate) new_profile_kind: ProviderKind,
    pub(crate) new_profile_auth: NewProfileAuth,
    pub(crate) new_profile_name_input: Entity<InputState>,
    pub(crate) new_profile_base_url_input: Entity<InputState>,
    pub(crate) new_profile_key_input: Entity<InputState>,
    pub(crate) pending_clear_new_profile: bool,
    pub(crate) creating_profile: bool,
    pub(crate) create_profile_feedback: Option<(String, bool)>,

    // Providers -> API Keys
    pub(crate) credential_inputs: HashMap<String, Entity<InputState>>,
    pub(crate) pending_clear_credential_inputs: Vec<String>,
    pub(crate) saving_credentials: bool,
    pub(crate) credentials_feedback: Option<(String, bool)>,

    // Providers -> OAuth
    pub(crate) oauth_session: Option<OAuthSessionState>,
    pub(crate) oauth_redirect_input: Entity<InputState>,
    pub(crate) pending_clear_oauth_redirect: bool,
    pub(crate) oauth_busy: bool,

    pub(crate) page_scroll: gpui::ScrollHandle,
    #[cfg(feature = "visual-snapshot")]
    snapshot_scroll_to_bottom: bool,

    last_api_ptr: Option<usize>,
    metrics: Entity<crate::views::metrics::MetricsPanel>,
    _subscriptions: Vec<Subscription>,
}

impl SettingsView {
    pub fn new(app_state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let default_model_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("e.g. gpt-6.2-sol or claude-opus-5-5")
        });
        let new_profile_name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Profile name (e.g. Work OpenAI)"));
        let new_profile_base_url_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Optional base URL (https://...)")
        });
        let new_profile_key_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("API key (sk-...)")
                .masked(true)
        });
        let oauth_redirect_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Paste redirect URL or authorization code…")
        });

        let mut credential_inputs = HashMap::new();
        for field in [
            "openrouter_api_key",
            "vercel_api_key",
            "gemini_api_key",
            "brave_api_key",
            "typesafe_api_key",
        ] {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Enter key…")
                    .masked(true)
            });
            credential_inputs.insert(field.to_owned(), input);
        }

        let initial_api_ptr = app_state
            .read(cx)
            .api
            .as_ref()
            .map(|a| Arc::as_ptr(a) as usize);

        let sub = cx.observe(&app_state, |this, state, cx| {
            let next_ptr = state.read(cx).api.as_ref().map(|a| Arc::as_ptr(a) as usize);
            if next_ptr != this.last_api_ptr {
                this.last_api_ptr = next_ptr;
                if next_ptr.is_some() {
                    this.reload_all(cx);
                }
            }
            cx.notify();
        });

        let metrics = cx.new(|cx| crate::views::metrics::MetricsPanel::new(app_state.clone(), cx));
        let mut view = Self {
            app_state,
            show_add_provider_form: false,
            config: None,
            credentials: None,
            profiles: Vec::new(),
            loading_data: false,
            config_error: None,
            connectors: None,
            connectors_loading: false,
            security_saving: false,
            security_error: None,
            selected_default_profile_id: None,
            default_model_input,
            pending_default_model_sync: None,
            saving_config: false,
            config_feedback: None,
            profiles_feedback: None,
            new_profile_kind: ProviderKind::OpenAI,
            new_profile_auth: NewProfileAuth::for_kind(ProviderKind::OpenAI),
            new_profile_name_input,
            new_profile_base_url_input,
            new_profile_key_input,
            pending_clear_new_profile: false,
            creating_profile: false,
            create_profile_feedback: None,
            credential_inputs,
            pending_clear_credential_inputs: Vec::new(),
            saving_credentials: false,
            credentials_feedback: None,
            oauth_session: None,
            oauth_redirect_input,
            pending_clear_oauth_redirect: false,
            oauth_busy: false,
            page_scroll: gpui::ScrollHandle::new(),
            #[cfg(feature = "visual-snapshot")]
            snapshot_scroll_to_bottom: false,
            last_api_ptr: initial_api_ptr,
            metrics,
            _subscriptions: vec![sub],
        };

        if initial_api_ptr.is_some() {
            view.reload_all(cx);
        }
        view.start_connectors_refresh(cx);

        #[cfg(feature = "visual-snapshot")]
        if let Some(fixture) = snapshot::current() {
            if let Some(config) = fixture.config {
                view.apply_loaded_config(config);
            }
            view.config_error = fixture.config_error;
            view.security_error = fixture.security_error;
            view.snapshot_scroll_to_bottom = fixture.scroll_to_bottom;
            view.connectors = fixture
                .connectors
                .map(|loaded| loaded.and_then(|value| connectors::parse_connectors(&value)));
        }

        view
    }

    fn spawn_api<F, T, C>(&self, cx: &mut Context<Self>, fut: F, on_complete: C)
    where
        F: std::future::Future<Output = T> + Send + 'static,
        T: Send + 'static,
        C: FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    {
        let rt = self.app_state.read(cx).runtime().clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        rt.spawn(async move {
            let res = fut.await;
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.await {
                let _ = this.update(cx, |view, cx| {
                    on_complete(view, res, cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn reload_all(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        self.loading_data = true;
        self.app_state.update(cx, |s, cx| s.refresh_usage(cx));
        self.refresh_connectors(cx);

        self.spawn_api(
            cx,
            async move {
                let config = api.get_config().await;
                let credentials = api.get_credentials().await;
                let profiles = api.list_profiles().await;
                (config, credentials, profiles)
            },
            |view, (config_res, creds_res, profiles_res), cx| {
                view.loading_data = false;
                match config_res {
                    Ok(cfg) => {
                        view.config_error = None;
                        view.apply_loaded_config(cfg);
                    }
                    Err(err) => view.config_error = Some(err.message),
                }
                if let Ok(creds) = creds_res {
                    view.credentials = Some(creds);
                }
                if let Ok(profiles) = profiles_res {
                    view.profiles = profiles;
                    view.reconcile_default_selection();
                }
                cx.notify();
            },
        );
    }

    pub(crate) fn apply_loaded_config(&mut self, cfg: Value) {
        if let Some(choice) = cfg.get("chat_model_choice").filter(|v| !v.is_null()) {
            if let Some(pid) = choice.get("profile_id").and_then(Value::as_str) {
                self.selected_default_profile_id = Some(pid.to_owned());
            }
            if let Some(model) = choice.get("model").and_then(Value::as_str) {
                self.pending_default_model_sync = Some(model.to_owned());
            }
        }
        self.config = Some(cfg);
    }

    pub(crate) fn fallback_model_for(&self, provider_kind: &str) -> String {
        match provider_kind {
            "anthropic" => self
                .config
                .as_ref()
                .and_then(|c| c.pointer("/anthropic/model"))
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("claude-opus-5-5")
                .to_owned(),
            "openrouter" => "openrouter/auto".to_owned(),
            _ => self
                .config
                .as_ref()
                .and_then(|c| c.pointer("/openai/model"))
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("gpt-6.2-sol")
                .to_owned(),
        }
    }

    fn reconcile_default_selection(&mut self) {
        let valid_current = self
            .selected_default_profile_id
            .as_deref()
            .is_some_and(|pid| self.profiles.iter().any(|p| p.id == pid));
        if !valid_current {
            self.selected_default_profile_id = self.profiles.first().map(|p| p.id.clone());
        }
        if self.pending_default_model_sync.is_none()
            && let Some(pid) = self.selected_default_profile_id.as_deref()
            && let Some(profile) = self.profiles.iter().find(|p| p.id == pid)
        {
            let model = if !profile.default_model.trim().is_empty() {
                profile.default_model.clone()
            } else {
                self.fallback_model_for(&profile.provider_kind)
            };
            self.pending_default_model_sync = Some(model);
        }
    }

    pub(crate) fn save_default_model(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        let model = self.default_model_input.read(cx).value().trim().to_owned();
        if model.is_empty() {
            self.config_feedback = Some(("Enter a default model ID before saving.".to_owned(), true));
            cx.notify();
            return;
        }
        let Some(profile_id) = self.selected_default_profile_id.clone() else {
            self.config_feedback = Some((
                "Add or select a provider profile first to save a default model.".to_owned(),
                true,
            ));
            cx.notify();
            return;
        };

        self.saving_config = true;
        self.config_feedback = None;
        let patch = json!({
            "chat_model_choice": {
                "profile_id": profile_id,
                "model": model,
            }
        });

        self.spawn_api(
            cx,
            async move { api.patch_config(patch).await },
            |view, res, _| {
                view.saving_config = false;
                match res {
                    Ok(updated) => {
                        view.apply_loaded_config(updated);
                        view.config_feedback = Some(("Default model saved.".to_owned(), false));
                    }
                    Err(err) => {
                        view.config_feedback = Some((err.message, true));
                    }
                }
            },
        );
    }

    pub(crate) fn activate_profile(
        &mut self,
        profile_id: &str,
        provider_kind: &str,
        default_model: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        let model = if !default_model.trim().is_empty() {
            default_model.trim().to_owned()
        } else {
            match provider_kind {
                "anthropic" => "claude-opus-5-5".to_owned(),
                "openrouter" => "openrouter/auto".to_owned(),
                _ => "gpt-6.2-sol".to_owned(),
            }
        };
        let patch = json!({
            "chat_model_choice": {
                "profile_id": profile_id,
                "model": model,
            }
        });
        self.profiles_feedback = None;
        self.spawn_api(
            cx,
            async move { api.patch_config(patch).await },
            |view, res, _| match res {
                Ok(updated) => {
                    view.apply_loaded_config(updated);
                    view.profiles_feedback = Some(("Active profile updated.".to_owned(), false));
                }
                Err(err) => {
                    view.profiles_feedback = Some((err.message, true));
                }
            },
        );
    }

    pub(crate) fn create_profile(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        let name = self
            .new_profile_name_input
            .read(cx)
            .value()
            .trim()
            .to_owned();
        let name = if name.is_empty() {
            self.new_profile_kind.title().to_owned()
        } else {
            name
        };
        // OpenAI and Anthropic sign in at their own endpoints.
        let base_url = if self.new_profile_auth == NewProfileAuth::OAuth {
            String::new()
        } else {
            self.new_profile_base_url_input
                .read(cx)
                .value()
                .trim()
                .to_owned()
        };
        let api_key = self.new_profile_key_input.read(cx).value().trim().to_owned();

        if self.new_profile_auth == NewProfileAuth::ApiKey && api_key.is_empty() {
            self.create_profile_feedback = Some(("API key is required for API-key profiles.".to_owned(), true));
            cx.notify();
            return;
        }

        let payload = json!({
            "name": name,
            "provider_kind": self.new_profile_kind.as_str(),
            "auth_method": self.new_profile_auth.as_str(),
            "base_url": if base_url.is_empty() { Value::Null } else { Value::String(base_url) },
            "api_key": if self.new_profile_auth == NewProfileAuth::ApiKey && !api_key.is_empty() {
                Value::String(api_key)
            } else {
                Value::Null
            }
        });

        self.creating_profile = true;
        self.create_profile_feedback = None;

        self.spawn_api(
            cx,
            async move { api.create_profile(payload).await },
            |view, res, cx| {
                view.creating_profile = false;
                match res {
                    Ok(_) => {
                        view.pending_clear_new_profile = true;
                        view.create_profile_feedback = Some(("Profile added.".to_owned(), false));
                        view.reload_all(cx);
                    }
                    Err(err) => {
                        view.create_profile_feedback = Some((err.message, true));
                    }
                }
            },
        );
    }

    pub(crate) fn delete_profile(&mut self, profile_id: &str, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        let id = profile_id.to_owned();
        self.profiles_feedback = None;
        self.spawn_api(
            cx,
            async move { api.delete_profile(&id).await },
            |view, res, cx| match res {
                Ok(_) => {
                    view.profiles_feedback = Some(("Profile deleted.".to_owned(), false));
                    view.reload_all(cx);
                }
                Err(err) => {
                    view.profiles_feedback = Some((err.message, true));
                }
            },
        );
    }

    pub(crate) fn save_credential_field(
        &mut self,
        field: &str,
        clear: bool,
        _window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };

        let value_opt = if clear {
            None
        } else {
            let val = self
                .credential_inputs
                .get(field)
                .map(|inp| inp.read(cx).value().trim().to_owned())
                .unwrap_or_default();
            if val.is_empty() {
                self.credentials_feedback = Some(("Enter a key value before saving.".to_owned(), true));
                cx.notify();
                return;
            }
            Some(val)
        };

        self.saving_credentials = true;
        self.credentials_feedback = None;
        let field_owned = field.to_owned();

        if let Some((kind, name)) = profile_key_provider(field) {
            let existing_or_id = self
                .profiles
                .iter()
                .find(|p| p.provider_kind == kind)
                .map(|p| p.id.clone());

            self.spawn_api(
                cx,
                async move {
                    if let Some(pid) = existing_or_id {
                        let patch = json!({
                            "profiles": {
                                pid: {
                                    "api_key": value_opt
                                }
                            }
                        });
                        api.patch_credentials(patch).await
                    } else if let Some(key) = value_opt {
                        let payload = json!({
                            "name": name,
                            "provider_kind": kind,
                            "auth_method": "apikey",
                            "base_url": Value::Null,
                            "api_key": key
                        });
                        api.create_profile(payload).await?;
                        api.get_credentials().await
                    } else {
                        api.get_credentials().await
                    }
                },
                move |view, res, cx| {
                    view.saving_credentials = false;
                    match res {
                        Ok(creds) => {
                            view.credentials = Some(creds);
                            view.pending_clear_credential_inputs.push(field_owned);
                            view.credentials_feedback =
                                Some(("Credentials updated.".to_owned(), false));
                            view.reload_all(cx);
                        }
                        Err(err) => {
                            view.credentials_feedback = Some((err.message, true));
                        }
                    }
                },
            );
            return;
        }

        let patch = json!({ field: value_opt });
        self.spawn_api(
            cx,
            async move { api.patch_credentials(patch).await },
            move |view, res, cx| {
                view.saving_credentials = false;
                match res {
                    Ok(creds) => {
                        view.credentials = Some(creds);
                        view.pending_clear_credential_inputs.push(field_owned);
                        view.credentials_feedback =
                            Some(("Credentials updated.".to_owned(), false));
                        view.app_state.update(cx, |s, cx| s.refresh_usage(cx));
                    }
                    Err(err) => {
                        view.credentials_feedback = Some((err.message, true));
                    }
                }
            },
        );
    }

    pub(crate) fn start_profile_oauth(&mut self, profile_id: &str, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        let pid = profile_id.to_owned();
        let label = self
            .profiles
            .iter()
            .find(|p| p.id == pid)
            .map(|p| format!("{} ({})", p.name, p.provider_title()))
            .unwrap_or_else(|| pid.clone());

        self.oauth_busy = true;
        self.profiles_feedback = None;

        self.spawn_api(
            cx,
            async move {
                let path = format!(
                    "/api/providers/{}/connect-oauth/start",
                    ApiClient::path_segment(&pid)
                );
                let resp: StartProfileOAuthResponse = api.post_json(&path, None).await?;
                Ok::<_, crate::client::ApiError>((pid, resp))
            },
            move |view, res, cx| {
                view.oauth_busy = false;
                match res {
                    Ok((pid, resp)) => {
                        let auth_url = resp.auth_url.clone();
                        view.app_state
                            .update(cx, |s, _| s.open_external_url(&auth_url));
                        let session_id = resp.session_id.clone();
                        let callback_listening = resp.callback_listening;
                        view.oauth_session = Some(OAuthSessionState {
                            profile_id: Some(pid.clone()),
                            label,
                            session_id: session_id.clone(),
                            auth_url: resp.auth_url,
                            callback_listening,
                            is_openrouter: false,
                            status: "waiting".to_owned(),
                            message: None,
                        });
                        if callback_listening {
                            view.poll_profile_oauth_until_done(pid, session_id, cx);
                        }
                    }
                    Err(err) => {
                        view.profiles_feedback = Some((err.message, true));
                    }
                }
            },
        );
    }

    fn poll_profile_oauth_until_done(
        &self,
        profile_id: String,
        session_id: String,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        self.spawn_api(
            cx,
            async move {
                let path = format!(
                    "/api/providers/{}/connect-oauth/status?session_id={}",
                    ApiClient::path_segment(&profile_id),
                    ApiClient::path_segment(&session_id)
                );
                for _ in 0..80 {
                    tokio::time::sleep(Duration::from_millis(1500)).await;
                    let status: ProfileOAuthStatusResponse = api.get(&path).await?;
                    if status.status != "waiting" {
                        return Ok::<_, crate::client::ApiError>((session_id, status));
                    }
                }
                Ok((
                    session_id,
                    ProfileOAuthStatusResponse {
                        status: "waiting".to_owned(),
                        message: Some("Still waiting; click Refresh status after signing in.".to_owned()),
                    },
                ))
            },
            |view, res, cx| match res {
                Ok((sid, status)) => {
                    if let Some(active) = view.oauth_session.as_mut()
                        && active.session_id == sid
                    {
                        active.status = status.status.clone();
                        active.message = status.message;
                    }
                    if status.status == "connected" {
                        view.reload_all(cx);
                    }
                }
                Err(err) => {
                    if let Some(active) = view.oauth_session.as_mut() {
                        active.message = Some(err.message);
                    }
                }
            },
        );
    }

    pub(crate) fn complete_profile_oauth(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        let Some(session) = self.oauth_session.as_ref() else {
            return;
        };
        let Some(profile_id) = session.profile_id.clone() else {
            return;
        };
        let session_id = session.session_id.clone();
        let redirect_url = self.oauth_redirect_input.read(cx).value().trim().to_owned();
        if redirect_url.is_empty() {
            if let Some(s) = self.oauth_session.as_mut() {
                s.message = Some("Paste the redirect URL or authorization code first.".to_owned());
            }
            cx.notify();
            return;
        }

        self.oauth_busy = true;
        self.spawn_api(
            cx,
            async move {
                let path = format!(
                    "/api/providers/{}/connect-oauth/complete",
                    ApiClient::path_segment(&profile_id)
                );
                let body = json!({
                    "session_id": session_id,
                    "redirect_url": redirect_url,
                });
                let _: Value = api.post_json(&path, Some(&body)).await?;
                Ok::<_, crate::client::ApiError>(())
            },
            |view, res, cx| {
                view.oauth_busy = false;
                match res {
                    Ok(()) => {
                        view.pending_clear_oauth_redirect = true;
                        if let Some(active) = view.oauth_session.as_mut() {
                            active.status = "connected".to_owned();
                            active.message = Some("Signed in successfully.".to_owned());
                        }
                        view.reload_all(cx);
                    }
                    Err(err) => {
                        if let Some(active) = view.oauth_session.as_mut() {
                            active.status = "failed".to_owned();
                            active.message = Some(err.message);
                        }
                    }
                }
            },
        );
    }

    pub(crate) fn refresh_oauth_status(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            self.reload_all(cx);
            return;
        };
        let Some(session) = self.oauth_session.as_ref() else {
            self.reload_all(cx);
            return;
        };
        let Some(profile_id) = session.profile_id.clone() else {
            self.reload_all(cx);
            return;
        };
        let session_id = session.session_id.clone();

        self.spawn_api(
            cx,
            async move {
                let path = format!(
                    "/api/providers/{}/connect-oauth/status?session_id={}",
                    ApiClient::path_segment(&profile_id),
                    ApiClient::path_segment(&session_id)
                );
                api.get::<ProfileOAuthStatusResponse>(&path).await
            },
            |view, res, cx| match res {
                Ok(status) => {
                    if let Some(active) = view.oauth_session.as_mut() {
                        active.status = status.status.clone();
                        active.message = status.message;
                    }
                    view.reload_all(cx);
                }
                Err(err) => {
                    if let Some(active) = view.oauth_session.as_mut() {
                        active.message = Some(err.message);
                    }
                }
            },
        );
    }

    pub(crate) fn start_openrouter_oauth(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        self.oauth_busy = true;
        self.profiles_feedback = None;

        self.spawn_api(
            cx,
            async move {
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                    .await
                    .map_err(|e| crate::client::ApiError::new(e.to_string(), None, None))?;
                let port = listener
                    .local_addr()
                    .map_err(|e| crate::client::ApiError::new(e.to_string(), None, None))?
                    .port();
                let callback_url = format!("http://localhost:{port}/openrouter/callback");
                let state = uuid::Uuid::new_v4().to_string();

                let start_resp: StartOpenRouterResponse = api
                    .post_json(
                        "/api/providers/openrouter/connect/start",
                        Some(&json!({
                            "callback_url": callback_url,
                            "state": state,
                        })),
                    )
                    .await?;
                Ok::<_, crate::client::ApiError>((listener, port, start_resp))
            },
            |view, res, cx| {
                view.oauth_busy = false;
                match res {
                    Ok((listener, port, start_resp)) => {
                        let auth_url = start_resp.auth_url.clone();
                        view.app_state
                            .update(cx, |s, _| s.open_external_url(&auth_url));
                        let session_id = start_resp.session_id.clone();
                        view.oauth_session = Some(OAuthSessionState {
                            profile_id: None,
                            label: "OpenRouter".to_owned(),
                            session_id: session_id.clone(),
                            auth_url: start_resp.auth_url,
                            callback_listening: true,
                            is_openrouter: true,
                            status: "waiting".to_owned(),
                            message: None,
                        });
                        view.wait_openrouter_callback(listener, port, session_id, cx);
                    }
                    Err(err) => {
                        view.profiles_feedback = Some((err.message, true));
                    }
                }
            },
        );
    }

    fn wait_openrouter_callback(
        &self,
        listener: tokio::net::TcpListener,
        port: u16,
        session_id: String,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        self.spawn_api(
            cx,
            async move {
                let accept = tokio::time::timeout(Duration::from_secs(300), listener.accept())
                    .await
                    .map_err(|_| {
                        crate::client::ApiError::new(
                            "OpenRouter OAuth timed out waiting for callback.",
                            None,
                            None,
                        )
                    })?
                    .map_err(|e| crate::client::ApiError::new(e.to_string(), None, None))?;

                let (mut stream, _) = accept;
                let mut buf = vec![0u8; 4096];
                let n = stream
                    .read(&mut buf)
                    .await
                    .map_err(|e| crate::client::ApiError::new(e.to_string(), None, None))?;
                let req_text = String::from_utf8_lossy(&buf[..n]);
                let req_path = req_text
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("/openrouter/callback");

                let body_html = "<!doctype html><html><body><p>OpenRouter connected. You can close this tab and return to RushDino.</p></body></html>";
                let http_resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body_html}",
                    body_html.len()
                );
                let _ = stream.write_all(http_resp.as_bytes()).await;

                let redirect_url = format!("http://localhost:{port}{req_path}");
                let _: Value = api
                    .post_json(
                        "/api/providers/openrouter/connect/complete",
                        Some(&json!({
                            "session_id": session_id,
                            "redirect_url": redirect_url,
                        })),
                    )
                    .await?;
                Ok::<_, crate::client::ApiError>(session_id)
            },
            |view, res, cx| match res {
                Ok(sid) => {
                    if let Some(active) = view.oauth_session.as_mut()
                        && active.session_id == sid
                    {
                        active.status = "connected".to_owned();
                        active.message = Some("OpenRouter connected.".to_owned());
                    }
                    view.reload_all(cx);
                }
                Err(err) => {
                    if let Some(active) = view.oauth_session.as_mut() {
                        active.status = "failed".to_owned();
                        active.message = Some(err.message);
                    }
                }
            },
        );
    }

    fn flush_pending_input_syncs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(model) = self.pending_default_model_sync.take() {
            self.default_model_input
                .update(cx, |input, cx| input.set_value(model, window, cx));
        }
        if self.pending_clear_new_profile {
            self.pending_clear_new_profile = false;
            self.new_profile_name_input
                .update(cx, |input, cx| input.set_value("", window, cx));
            self.new_profile_base_url_input
                .update(cx, |input, cx| input.set_value("", window, cx));
            self.new_profile_key_input
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        if self.pending_clear_oauth_redirect {
            self.pending_clear_oauth_redirect = false;
            self.oauth_redirect_input
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        if !self.pending_clear_credential_inputs.is_empty() {
            let fields = std::mem::take(&mut self.pending_clear_credential_inputs);
            for field in fields {
                if let Some(input) = self.credential_inputs.get(&field) {
                    input.update(cx, |inp, cx| inp.set_value("", window, cx));
                }
            }
        }
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.flush_pending_input_syncs(window, cx);

        let rush = *cx.rush_theme();
        let (active_section, is_using_credits) = {
            let s = self.app_state.read(cx);
            (s.active_settings_section, s.is_using_credits())
        };

        let nav_row = |id: &'static str,
                       kind: SettingsSectionKind,
                       label: &'static str,
                       icon: gpui::AnyElement,
                       show_dot: bool| {
            let selected = active_section == kind;
            h_flex()
                .id(id)
                .w_full()
                .h(px(34.0))
                .px_2p5()
                .gap_2p5()
                .items_center()
                .justify_between()
                .rounded(RADIUS_MD)
                .cursor_pointer()
                .when(selected, |this| this.bg(rush.selection))
                .when(!selected, |this| this.hover(|s| s.bg(rush.fill)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if kind == SettingsSectionKind::General {
                        this.refresh_connectors(cx);
                    }
                    this.app_state.update(cx, |s, cx| {
                        s.navigate_settings(kind, cx);
                        match kind {
                            SettingsSectionKind::General => s.refresh_capabilities(cx),
                            SettingsSectionKind::Providers => s.refresh_usage(cx),
                            SettingsSectionKind::Security => {}
                            SettingsSectionKind::Metrics => {}
                        }
                    });
                    cx.notify();
                }))
                .child(
                    h_flex()
                        .items_center()
                        .gap_2p5()
                        .child(icon)
                        .child(
                            div()
                                .text_size(TYPE_SECONDARY)
                                .text_color(if selected {
                                    rush.text
                                } else {
                                    rush.text_muted
                                })
                                .child(label),
                        ),
                )
                .when(show_dot, |this| {
                    this.child(
                        div()
                            .size(px(6.0))
                            .rounded(crate::theme::RADIUS_PILL)
                            .bg(rush.attention_fill),
                    )
                })
        };

        let general_selected = active_section == SettingsSectionKind::General;
        let providers_selected = active_section == SettingsSectionKind::Providers;
        let security_selected = active_section == SettingsSectionKind::Security;
        let metrics_selected = active_section == SettingsSectionKind::Metrics;

        // Header row with the "Settings" title beside the traffic lights, then a flat list of
        // 34px nav rows.
        let nav_list = v_flex()
            .w_full()
            .px_2()
            .pt_1()
            .pb_3()
            .gap_0p5()
            .child(nav_row(
                "settings-nav-general",
                SettingsSectionKind::General,
                "General",
                Icon::new(KitIcon::SlidersHorizontal)
                    .size(px(16.0))
                    .text_color(if general_selected {
                        rush.text
                    } else {
                        rush.icon
                    })
                    .into_any_element(),
                false,
            ))
            .child(nav_row(
                "settings-nav-providers",
                SettingsSectionKind::Providers,
                "Providers",
                Icon::new(IconName::Cpu)
                    .size(px(16.0))
                    .text_color(if providers_selected {
                        rush.text
                    } else {
                        rush.icon
                    })
                    .into_any_element(),
                is_using_credits,
            ))
            .child(nav_row(
                "settings-nav-security",
                SettingsSectionKind::Security,
                "Security",
                Icon::new(KitIcon::ShieldCheck)
                    .size(px(16.0))
                    .text_color(if security_selected {
                        rush.text
                    } else {
                        rush.icon
                    })
                    .into_any_element(),
                false,
            ))
            .child(nav_row(
                "settings-nav-metrics",
                SettingsSectionKind::Metrics,
                "Metrics",
                Icon::new(IconName::ChartPie)
                    .size(px(16.0))
                    .text_color(if metrics_selected {
                        rush.text
                    } else {
                        rush.icon
                    })
                    .into_any_element(),
                false,
            ));

        let sidebar = v_flex()
            .id("settings-subnav")
            .w(px(232.0))
            .h_full()
            .flex_shrink_0()
            .border_r_1()
            .border_color(rush.hair)
            .child(
                crate::shell::window_drag(h_flex().id("settings-subnav-header"))
                    .h(crate::shell::PAGE_HEADER_HEIGHT)
                    .flex_shrink_0()
                    .pl(crate::shell::clear_lights_beside_rail(px(16.0), window))
                    .pr_4()
                    .items_center()
                    .text_size(TYPE_BODY)
                    .line_height(px(20.0))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(rush.text)
                    .child("Settings"),
            )
            .child(nav_list);

        let page_content = match active_section {
            SettingsSectionKind::General => general::render_general_section(self, &rush, cx),
            SettingsSectionKind::Providers => providers::render_providers_section(self, &rush, cx),
            SettingsSectionKind::Security => security::render_security_section(self, &rush, cx),
            SettingsSectionKind::Metrics => self.metrics.clone().into_any_element(),
        };

        #[cfg(feature = "visual-snapshot")]
        if self.snapshot_scroll_to_bottom {
            self.page_scroll.scroll_to_bottom();
        }

        let page = div()
            .id("settings-page-scroll")
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(rush.canvas)
            .overflow_y_scroll()
            .track_scroll(&self.page_scroll)
            .vertical_scrollbar(&self.page_scroll)
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(688.0))
                    .mx_auto()
                    .px_6()
                    .pb_6()
                    // The page's blank top drags the window; it scrolls away with the page.
                    .child(
                        crate::shell::window_drag(div().id("settings-page-top"))
                            .w_full()
                            .h(px(24.0))
                            .flex_shrink_0(),
                    )
                    .child(page_content)
                    .when(self.loading_data && self.config.is_none(), |this| {
                        this.child(
                            div()
                                .pt_4()
                                .text_size(TYPE_MICRO)
                                .text_color(rush.text_subtle)
                                .child("Syncing settings with server…"),
                        )
                    }),
            );

        h_flex().size_full().child(sidebar).child(page)
    }
}
