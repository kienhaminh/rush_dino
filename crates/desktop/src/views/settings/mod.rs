mod components;
mod connectors;
mod general;
mod providers;
#[cfg(feature = "visual-snapshot")]
pub mod snapshot;
pub(crate) mod usage;

#[cfg(test)]
mod connectors_tests;
#[cfg(test)]
mod settings_tests;

use std::collections::HashMap;
use std::time::Duration;

use gpui::{
    AppContext as _, Context, Entity, InteractiveElement, IntoElement, ParentElement, Render,
    StatefulInteractiveElement, Styled, Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{Icon, IconName, h_flex, input::InputState, scroll::ScrollableElement as _, v_flex};
use gpui_kit_assets::IconName as KitIcon;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::client::ApiClient;
use crate::client::openrouter_oauth::OpenRouterCallbackListener;
use crate::models::{ProviderKind, ProviderProfileSummary, UpdateMode, UpdateStatusSnapshot};
use crate::state::{AppState, NavSection, SettingsSectionKind};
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

    // General -> Updates
    pub(crate) update_status: Option<UpdateStatusSnapshot>,
    pub(crate) update_busy: bool,
    pub(crate) update_feedback: Option<(String, bool)>,

    // General -> Default model
    pub(crate) selected_default_profile_id: Option<String>,
    pub(crate) default_model_input: Entity<InputState>,
    pub(crate) pending_default_model_sync: Option<String>,
    pub(crate) saving_config: bool,
    pub(crate) config_feedback: Option<(String, bool)>,

    // Providers -> Profiles & Add profile
    pub(crate) profiles_feedback: Option<(String, bool)>,
    pub(crate) confirm_delete_profile_id: Option<String>,
    pub(crate) deleting_profile_id: Option<String>,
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
    oauth_task: Option<gpui::Task<()>>,
    oauth_cancel_tx: Option<tokio::sync::oneshot::Sender<()>>,

    pub(crate) page_scroll: gpui::ScrollHandle,
    #[cfg(feature = "visual-snapshot")]
    snapshot_scroll_to_bottom: bool,

    last_connection_generation: u64,
    loaded_for_generation: Option<u64>,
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
            "tinyfish_api_key",
            "typesafe_api_key",
        ] {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Enter key…")
                    .masked(true)
            });
            credential_inputs.insert(field.to_owned(), input);
        }

        let (initial_gen, initial_ready_settings) = {
            let s = app_state.read(cx);
            (
                s.connection_generation,
                s.api.is_some() && s.active_section == NavSection::Settings,
            )
        };

        let sub = cx.observe(&app_state, |this, state, cx| {
            let (next_gen, api_ready, on_settings) = {
                let s = state.read(cx);
                (
                    s.connection_generation,
                    s.api.is_some(),
                    s.active_section == NavSection::Settings,
                )
            };
            if next_gen != this.last_connection_generation {
                this.last_connection_generation = next_gen;
                this.loaded_for_generation = None;
                this.reset_cached_server_data();
            }
            if api_ready && on_settings && this.loaded_for_generation != Some(next_gen) {
                this.loaded_for_generation = Some(next_gen);
                this.reload_all(cx);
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
            update_status: None,
            update_busy: false,
            update_feedback: None,
            selected_default_profile_id: None,
            default_model_input,
            pending_default_model_sync: None,
            saving_config: false,
            config_feedback: None,
            profiles_feedback: None,
            confirm_delete_profile_id: None,
            deleting_profile_id: None,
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
            oauth_task: None,
            oauth_cancel_tx: None,
            page_scroll: gpui::ScrollHandle::new(),
            #[cfg(feature = "visual-snapshot")]
            snapshot_scroll_to_bottom: false,
            last_connection_generation: initial_gen,
            loaded_for_generation: None,
            metrics,
            _subscriptions: vec![sub],
        };

        if initial_ready_settings {
            view.loaded_for_generation = Some(initial_gen);
            view.reload_all(cx);
        }
        view.start_connectors_refresh(cx);

        #[cfg(feature = "visual-snapshot")]
        if let Some(fixture) = snapshot::current() {
            if let Some(config) = fixture.config {
                view.apply_loaded_config(config);
            }
            view.config_error = fixture.config_error;
            view.snapshot_scroll_to_bottom = fixture.scroll_to_bottom;
            view.connectors = fixture
                .connectors
                .map(|loaded| loaded.and_then(|value| connectors::parse_connectors(&value)));
            if let Some(update_status) = fixture.update_status {
                view.update_status = Some(update_status);
            }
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

    fn cancel_oauth_background(&mut self) {
        self.oauth_task = None;
        if let Some(tx) = self.oauth_cancel_tx.take() {
            let _ = tx.send(());
        }
    }

    pub(crate) fn dismiss_oauth_session(&mut self, cx: &mut Context<Self>) {
        self.cancel_oauth_background();
        self.oauth_session = None;
        cx.notify();
    }

    fn reset_cached_server_data(&mut self) {
        self.cancel_oauth_background();
        self.config = None;
        self.credentials = None;
        self.profiles.clear();
        self.loading_data = false;
        self.config_error = None;
        self.connectors = None;
        self.connectors_loading = false;
        self.update_status = None;
        self.update_busy = false;
        self.update_feedback = None;
        self.selected_default_profile_id = None;
        self.pending_default_model_sync = None;
        self.saving_config = false;
        self.config_feedback = None;
        self.profiles_feedback = None;
        self.confirm_delete_profile_id = None;
        self.deleting_profile_id = None;
        self.create_profile_feedback = None;
        self.saving_credentials = false;
        self.credentials_feedback = None;
        self.oauth_session = None;
        self.oauth_busy = false;
    }

    pub(crate) fn reload_all(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        let conn_gen = self.last_connection_generation;
        self.loading_data = true;
        self.refresh_connectors(cx);

        self.spawn_api(
            cx,
            async move {
                let config = api.get_config().await;
                let credentials = api.get_credentials().await;
                let profiles = api.list_profiles().await;
                let update_status = api.get_version_status().await;
                (config, credentials, profiles, update_status)
            },
            move |view, (config_res, creds_res, profiles_res, update_res), _| {
                if view.last_connection_generation != conn_gen {
                    return;
                }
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
                if let Ok(status) = update_res {
                    view.update_status = Some(status);
                }
            },
        );
    }

    pub(crate) fn set_update_mode(&mut self, mode: UpdateMode, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        if self.update_busy {
            return;
        }
        self.update_busy = true;
        self.update_feedback = None;
        self.spawn_api(
            cx,
            async move { api.patch_version_mode(mode).await },
            |view, res, _| {
                view.update_busy = false;
                match res {
                    Ok(status) => {
                        view.update_status = Some(status);
                        view.update_feedback = None;
                    }
                    Err(err) => {
                        view.update_feedback = Some((err.message, true));
                    }
                }
            },
        );
        cx.notify();
    }

    pub(crate) fn check_updates(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        if self.update_busy {
            return;
        }
        self.update_busy = true;
        self.update_feedback = None;
        self.spawn_api(
            cx,
            async move { api.post_version_check().await },
            |view, res, _| {
                view.update_busy = false;
                match res {
                    Ok(status) => {
                        let msg = if let Some(staged) = status.staged.as_ref() {
                            format!("Update v{} staged and ready.", staged.version)
                        } else {
                            "No newer stable release is available.".to_owned()
                        };
                        view.update_status = Some(status);
                        view.update_feedback = Some((msg, false));
                    }
                    Err(err) => {
                        view.update_feedback = Some((err.message, true));
                    }
                }
            },
        );
        cx.notify();
    }

    pub(crate) fn retry_update(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        if self.update_busy {
            return;
        }
        self.update_busy = true;
        self.update_feedback = None;
        self.spawn_api(
            cx,
            async move { api.post_version_retry().await },
            |view, res, _| {
                view.update_busy = false;
                match res {
                    Ok(status) => {
                        view.update_status = Some(status);
                        view.update_feedback =
                            Some(("Retry queued for the managed launcher.".to_owned(), false));
                    }
                    Err(err) => {
                        view.update_feedback = Some((err.message, true));
                    }
                }
            },
        );
        cx.notify();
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
                        view.app_state
                            .update(cx, |s, cx| s.refresh_setup_catalog(cx));
                        view.reload_all(cx);
                    }
                    Err(err) => {
                        view.create_profile_feedback = Some((err.message, true));
                    }
                }
            },
        );
    }

    pub(crate) fn request_delete_profile(&mut self, profile_id: &str, cx: &mut Context<Self>) {
        self.confirm_delete_profile_id = Some(profile_id.to_owned());
        cx.notify();
    }

    pub(crate) fn cancel_delete_profile(&mut self, cx: &mut Context<Self>) {
        if self.confirm_delete_profile_id.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn delete_profile(&mut self, profile_id: &str, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        if self.deleting_profile_id.is_some() {
            return;
        }
        let id = profile_id.to_owned();
        self.confirm_delete_profile_id = None;
        self.deleting_profile_id = Some(id.clone());
        self.profiles_feedback = None;
        cx.notify();
        self.spawn_api(
            cx,
            async move { api.delete_profile(&id).await },
            |view, res, cx| {
                view.deleting_profile_id = None;
                match res {
                    Ok(_) => {
                        view.profiles_feedback = Some(("Profile deleted.".to_owned(), false));
                        view.app_state
                            .update(cx, |s, cx| s.refresh_setup_catalog(cx));
                        view.reload_all(cx);
                    }
                    Err(err) => {
                        view.profiles_feedback = Some((err.message, true));
                    }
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
            let existing_or_id_was_none = existing_or_id.is_none();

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
                            view.app_state.update(cx, |s, cx| {
                                s.refresh_usage(cx);
                                s.refresh_setup_catalog(cx);
                            });
                            if existing_or_id_was_none {
                                view.reload_all(cx);
                            }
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

        self.cancel_oauth_background();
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
        &mut self,
        profile_id: String,
        session_id: String,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        let rt = self.app_state.read(cx).runtime().clone();
        let expected_sid = session_id.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        rt.spawn(async move {
            let path = format!(
                "/api/providers/{}/connect-oauth/status?session_id={}",
                ApiClient::path_segment(&profile_id),
                ApiClient::path_segment(&session_id)
            );
            let res = async {
                for _ in 0..80 {
                    tokio::time::sleep(Duration::from_millis(1500)).await;
                    let status: ProfileOAuthStatusResponse = api.get(&path).await?;
                    if status.status != "waiting" {
                        return Ok::<_, crate::client::ApiError>(status);
                    }
                }
                Ok(ProfileOAuthStatusResponse {
                    status: "waiting".to_owned(),
                    message: Some("Still waiting; click Refresh status after signing in.".to_owned()),
                })
            }
            .await;
            let _ = tx.send(res);
        });
        self.oauth_task = Some(cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.await {
                let _ = this.update(cx, |view, cx| {
                    view.oauth_task = None;
                    match res {
                        Ok(status) => {
                            if let Some(active) = view.oauth_session.as_mut()
                                && active.session_id == expected_sid
                            {
                                active.status = status.status.clone();
                                active.message = status.message;
                            }
                            if status.status == "connected" {
                                view.app_state
                                    .update(cx, |s, cx| s.refresh_setup_catalog(cx));
                                view.reload_all(cx);
                            }
                        }
                        Err(err) => {
                            if let Some(active) = view.oauth_session.as_mut()
                                && active.session_id == expected_sid
                            {
                                active.message = Some(err.message);
                            }
                        }
                    }
                    cx.notify();
                });
            }
        }));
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
        let session_id_done = session_id.clone();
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
            move |view, res, cx| {
                view.oauth_busy = false;
                match res {
                    Ok(()) => {
                        view.cancel_oauth_background();
                        view.pending_clear_oauth_redirect = true;
                        if let Some(active) = view.oauth_session.as_mut()
                            && active.session_id == session_id_done
                        {
                            active.status = "connected".to_owned();
                            active.message = Some("Signed in successfully.".to_owned());
                        }
                        view.app_state
                            .update(cx, |s, cx| s.refresh_setup_catalog(cx));
                        view.reload_all(cx);
                    }
                    Err(err) => {
                        if let Some(active) = view.oauth_session.as_mut()
                            && active.session_id == session_id_done
                        {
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
        let expected_sid = session_id.clone();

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
            move |view, res, cx| match res {
                Ok(status) => {
                    if let Some(active) = view.oauth_session.as_mut()
                        && active.session_id == expected_sid
                    {
                        active.status = status.status.clone();
                        active.message = status.message;
                    }
                    if status.status == "connected" {
                        view.app_state
                            .update(cx, |s, cx| s.refresh_setup_catalog(cx));
                        view.reload_all(cx);
                    }
                }
                Err(err) => {
                    if let Some(active) = view.oauth_session.as_mut()
                        && active.session_id == expected_sid
                    {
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
        self.cancel_oauth_background();
        self.oauth_busy = true;
        self.profiles_feedback = None;

        self.spawn_api(
            cx,
            async move {
                let listener = OpenRouterCallbackListener::bind().await?;
                let callback_url = listener.callback_url();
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
                Ok::<_, crate::client::ApiError>((listener, start_resp))
            },
            move |view, res, cx| {
                view.oauth_busy = false;
                match res {
                    Ok((listener, start_resp)) => {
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
                        view.wait_openrouter_callback(listener, session_id, cx);
                    }
                    Err(err) => {
                        view.profiles_feedback = Some((err.message, true));
                    }
                }
            },
        );
    }

    fn wait_openrouter_callback(
        &mut self,
        listener: OpenRouterCallbackListener,
        session_id: String,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        let rt = self.app_state.read(cx).runtime().clone();
        let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
        self.oauth_cancel_tx = Some(cancel_tx);
        let expected_sid = session_id.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        rt.spawn(async move {
            let res = async {
                let Some(redirect_url) = listener.wait_for_redirect(cancel_rx).await? else {
                    return Ok::<_, crate::client::ApiError>(false);
                };
                let _: Value = api
                    .post_json(
                        "/api/providers/openrouter/connect/complete",
                        Some(&json!({
                            "session_id": session_id,
                            "redirect_url": redirect_url,
                        })),
                    )
                    .await?;
                Ok(true)
            }
            .await;
            let _ = tx.send(res);
        });
        self.oauth_task = Some(cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.await {
                let _ = this.update(cx, |view, cx| {
                    view.oauth_task = None;
                    view.oauth_cancel_tx = None;
                    match res {
                        Ok(true) => {
                            if let Some(active) = view.oauth_session.as_mut()
                                && active.session_id == expected_sid
                            {
                                active.status = "connected".to_owned();
                                active.message = Some("OpenRouter connected.".to_owned());
                            }
                            view.app_state
                                .update(cx, |s, cx| s.refresh_setup_catalog(cx));
                            view.reload_all(cx);
                        }
                        Ok(false) => {}
                        Err(err) => {
                            if let Some(active) = view.oauth_session.as_mut()
                                && active.session_id == expected_sid
                            {
                                active.status = "failed".to_owned();
                                active.message = Some(err.message);
                            }
                        }
                    }
                    cx.notify();
                });
            }
        }));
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
        let metrics_selected = active_section == SettingsSectionKind::Metrics;

        // Header row, "Settings" title (36px), then a flat list of 34px nav rows.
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
            .pt_2()
            .child(
                h_flex()
                    .h(px(36.0))
                    .flex_shrink_0()
                    .px_4()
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
                    .p_6()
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
