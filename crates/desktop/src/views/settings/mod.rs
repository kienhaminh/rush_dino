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

use gpui::{
    AppContext as _, Context, Entity, Focusable as _, InteractiveElement, IntoElement, ParentElement,
    Render, StatefulInteractiveElement, Styled, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{Icon, IconName, h_flex, input::InputState, scroll::ScrollableElement as _, v_flex};
use gpui_kit_assets::IconName as KitIcon;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::client::openrouter_oauth::OpenRouterCallbackListener;
use crate::models::{CliProviderStatus, ProviderProfileSummary, UpdateMode, UpdateStatusSnapshot};
use crate::state::{AppState, NavSection, SettingsSectionKind};
use crate::theme::{ActiveRushTheme, RADIUS_MD, TYPE_BODY, TYPE_MICRO, TYPE_SECONDARY};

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
    pub label: String,
    pub session_id: String,
    pub auth_url: String,
    pub status: String,
    pub message: Option<String>,
}

#[derive(Debug, Deserialize)]
struct StartOpenRouterResponse {
    session_id: String,
    auth_url: String,
}

/// Whether `SettingsView` should reload server data on an `AppState` notification.
/// Reloads on entry to Settings or on a connection generation change, while suppressing
/// duplicate requests if a reload is already in flight.
pub(crate) fn should_reload_on_settings_observe(
    api_ready: bool,
    on_settings: bool,
    was_on_settings: bool,
    loaded_for_generation: Option<u64>,
    next_gen: u64,
    loading_data: bool,
) -> bool {
    api_ready
        && on_settings
        && !loading_data
        && (!was_on_settings || loaded_for_generation != Some(next_gen))
}

/// Only updates the selected default profile from server config if the user has not
/// picked a different profile locally since the last sync.
pub(crate) fn should_sync_default_profile(selected: Option<&str>, synced: Option<&str>) -> bool {
    selected.is_none() || selected == synced
}

/// Only updates `default_model_input` from server config when the input is not focused
/// and still matches the last synced value (or is empty before the first sync).
pub(crate) fn should_sync_default_model_input(
    current: &str,
    synced: Option<&str>,
    is_focused: bool,
) -> bool {
    !is_focused
        && match synced {
            None => current.trim().is_empty(),
            Some(prev) => current == prev,
        }
}

pub struct SettingsView {
    pub(crate) app_state: Entity<AppState>,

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
    synced_default_profile_id: Option<String>,
    pub(crate) default_model_input: Entity<InputState>,
    pub(crate) pending_default_model_sync: Option<String>,
    synced_default_model: Option<String>,
    pub(crate) saving_config: bool,
    pub(crate) config_feedback: Option<(String, bool)>,

    // Providers -> Auto-detected CLIs (`None` until the first load)
    pub(crate) cli_providers: Option<Result<Vec<CliProviderStatus>, String>>,
    pub(crate) cli_providers_loading: bool,
    pub(crate) cli_providers_feedback: Option<(String, bool)>,

    // Providers -> API Keys
    pub(crate) credential_inputs: HashMap<String, Entity<InputState>>,
    pub(crate) pending_clear_credential_inputs: Vec<String>,
    pub(crate) saving_credentials: bool,
    pub(crate) credentials_feedback: Option<(String, bool)>,

    // Providers -> OpenRouter OAuth
    pub(crate) oauth_session: Option<OAuthSessionState>,
    pub(crate) oauth_busy: bool,
    oauth_task: Option<gpui::Task<()>>,
    oauth_cancel_tx: Option<tokio::sync::oneshot::Sender<()>>,

    pub(crate) page_scroll: gpui::ScrollHandle,
    #[cfg(feature = "visual-snapshot")]
    snapshot_scroll_to_bottom: bool,

    was_on_settings: bool,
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

        let (initial_gen, initial_api_ready, initial_on_settings) = {
            let s = app_state.read(cx);
            (
                s.connection_generation,
                s.api.is_some(),
                s.active_section == NavSection::Settings,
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
            let prev_gen = this.last_connection_generation;
            if next_gen != prev_gen {
                this.last_connection_generation = next_gen;
                this.loaded_for_generation = None;
                this.reset_cached_server_data();
            }
            let should_reload = should_reload_on_settings_observe(
                api_ready,
                on_settings,
                this.was_on_settings,
                this.loaded_for_generation,
                next_gen,
                this.loading_data,
            );
            this.was_on_settings = on_settings;
            if should_reload {
                this.loaded_for_generation = Some(next_gen);
                this.reload_all(cx);
            }
            if on_settings || next_gen != prev_gen {
                cx.notify();
            }
        });

        let metrics = cx.new(|cx| crate::views::metrics::MetricsPanel::new(app_state.clone(), cx));
        let mut view = Self {
            app_state,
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
            synced_default_profile_id: None,
            default_model_input,
            pending_default_model_sync: None,
            synced_default_model: None,
            saving_config: false,
            config_feedback: None,
            cli_providers: None,
            cli_providers_loading: false,
            cli_providers_feedback: None,
            credential_inputs,
            pending_clear_credential_inputs: Vec::new(),
            saving_credentials: false,
            credentials_feedback: None,
            oauth_session: None,
            oauth_busy: false,
            oauth_task: None,
            oauth_cancel_tx: None,
            page_scroll: gpui::ScrollHandle::new(),
            #[cfg(feature = "visual-snapshot")]
            snapshot_scroll_to_bottom: false,
            was_on_settings: initial_on_settings,
            last_connection_generation: initial_gen,
            loaded_for_generation: None,
            metrics,
            _subscriptions: vec![sub],
        };

        if initial_api_ready && initial_on_settings {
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
            if let Some(clis) = fixture.cli_providers {
                view.cli_providers = Some(clis);
            }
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
        self.synced_default_profile_id = None;
        self.pending_default_model_sync = None;
        self.synced_default_model = None;
        self.saving_config = false;
        self.config_feedback = None;
        self.cli_providers = None;
        self.cli_providers_loading = false;
        self.cli_providers_feedback = None;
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
        self.cli_providers_loading = true;
        self.refresh_connectors(cx);

        let fast_api = api.clone();
        self.spawn_api(
            cx,
            async move {
                tokio::join!(
                    fast_api.get_config(),
                    fast_api.get_credentials(),
                    fast_api.list_profiles(),
                    fast_api.get_version_status(),
                )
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

        self.spawn_api(
            cx,
            async move { api.get_cli_providers().await },
            move |view, cli_res, _| {
                if view.last_connection_generation != conn_gen {
                    return;
                }
                view.cli_providers_loading = false;
                match cli_res {
                    Ok(clis) => {
                        view.cli_providers = Some(Ok(clis));
                        view.cli_providers_feedback = None;
                    }
                    Err(err) => {
                        if matches!(view.cli_providers, Some(Ok(_))) {
                            view.cli_providers_feedback = Some((err.message, true));
                        } else {
                            view.cli_providers = Some(Err(err.message));
                        }
                    }
                }
            },
        );
    }

    pub(crate) fn refresh_cli_providers_and_usage(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        if self.cli_providers_loading {
            return;
        }
        let conn_gen = self.last_connection_generation;
        self.cli_providers_loading = true;
        self.cli_providers_feedback = None;
        cx.notify();

        self.spawn_api(
            cx,
            async move { api.refresh_cli_providers().await },
            move |view, res, cx| {
                if view.last_connection_generation != conn_gen {
                    return;
                }
                view.cli_providers_loading = false;
                match res {
                    Ok(clis) => view.cli_providers = Some(Ok(clis)),
                    Err(err) => view.cli_providers_feedback = Some((err.message, true)),
                }
                view.app_state.update(cx, |s, cx| s.refresh_usage(cx));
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
                if should_sync_default_profile(
                    self.selected_default_profile_id.as_deref(),
                    self.synced_default_profile_id.as_deref(),
                ) {
                    self.selected_default_profile_id = Some(pid.to_owned());
                }
                self.synced_default_profile_id = Some(pid.to_owned());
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
                "profile_id": profile_id.clone(),
                "model": model.clone(),
            }
        });

        self.spawn_api(
            cx,
            async move { api.patch_config(patch).await },
            move |view, res, _| {
                view.saving_config = false;
                match res {
                    Ok(updated) => {
                        view.selected_default_profile_id = Some(profile_id.clone());
                        view.synced_default_profile_id = Some(profile_id);
                        view.synced_default_model = Some(model);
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
                                s.force_refresh_setup_catalog(cx);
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

    pub(crate) fn start_openrouter_oauth(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        self.cancel_oauth_background();
        self.oauth_busy = true;
        self.credentials_feedback = None;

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
                            label: "OpenRouter".to_owned(),
                            session_id: session_id.clone(),
                            auth_url: start_resp.auth_url,
                            status: "waiting".to_owned(),
                            message: None,
                        });
                        view.wait_openrouter_callback(listener, session_id, cx);
                    }
                    Err(err) => {
                        view.credentials_feedback = Some((err.message, true));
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
                                .update(cx, |s, cx| s.force_refresh_setup_catalog(cx));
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
            let current = self.default_model_input.read(cx).value().to_string();
            let is_focused = self.default_model_input.focus_handle(cx).is_focused(window);
            if should_sync_default_model_input(
                &current,
                self.synced_default_model.as_deref(),
                is_focused,
            ) {
                if current != model {
                    self.default_model_input
                        .update(cx, |input, cx| input.set_value(model.clone(), window, cx));
                }
                self.synced_default_model = Some(model);
            } else if current == model {
                self.synced_default_model = Some(model);
            }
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
            .w(px(crate::theme::PAGE_SIDEBAR_WIDTH))
            .h_full()
            .flex_shrink_0()
            .child(
                crate::shell::window_drag(h_flex().id("settings-subnav-header"))
                    .h(crate::shell::WINDOW_HEADER_HEIGHT)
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
            .rounded_tl(crate::theme::RADIUS_WORK).rounded_bl(crate::theme::RADIUS_WORK)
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
