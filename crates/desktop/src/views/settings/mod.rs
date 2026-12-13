mod app;
mod components;
mod connectors;
mod desktop_clis;
mod devices;
mod dialogs;
mod mcp_servers;
pub(crate) use desktop_clis::{DesktopCli, detect_desktop_clis};
mod move_data;
mod providers;
mod server;
#[cfg(feature = "visual-snapshot")]
pub mod snapshot;
mod subscription_oauth;
pub(crate) mod usage;

#[cfg(test)]
mod connectors_tests;
#[cfg(test)]
mod settings_tests;

use std::collections::HashMap;

use gpui::{
    AppContext as _, Context, Entity, InteractiveElement, IntoElement, ParentElement, Render,
    StatefulInteractiveElement, Styled, Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Icon, IconName, h_flex,
    input::{InputEvent, InputState},
    scroll::ScrollableElement as _,
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::client::openrouter_oauth::OpenRouterCallbackListener;
use crate::models::{CliProviderStatus, ProviderProfileSummary, UpdateMode, UpdateStatusSnapshot};
use crate::state::{AppState, NavSection, SettingsSectionKind};
use crate::theme::{ActiveRushTheme, NOTE_HIDE_AFTER, RADIUS_SM, TYPE_MICRO, TYPE_SECONDARY};

/// Height of a Settings sidebar row. With [`NAV_ROW_GAP`] rows keep the rail's 36px pitch, and
/// [`NAV_LIST_TOP`] puts each row's centre on a rail button's centre line.
const NAV_ROW_HEIGHT: gpui::Pixels = px(32.0);
const NAV_ROW_GAP: gpui::Pixels = px(4.0);
const NAV_LIST_TOP: gpui::Pixels = px(8.0);

/// One `(message, is_error)` note on a Settings page, such as `credentials_feedback`.
pub(crate) type NoteSlot = fn(&mut SettingsView) -> Option<&mut Option<(String, bool)>>;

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

// A visit ends when Providers closes or the connection drops. Record it before
// issuing requests so their AppState notifications cannot trigger a refresh loop.
fn entered_models(previous: &mut Option<u64>, state: &AppState) -> bool {
    let current = (state.api.is_some()
        && state.server_status.is_ready()
        && state.active_section == NavSection::Settings
        && state.active_settings_section == SettingsSectionKind::Providers)
        .then_some(state.connection_generation);
    let last = std::mem::replace(previous, current);
    current.is_some() && last != current
}

pub struct SettingsView {
    pub(crate) app_state: Entity<AppState>,

    pub(crate) config: Option<Value>,
    /// Where a server on another machine runs.
    pub(crate) server_host: Option<crate::models::chat::ServerHost>,
    pub(crate) credentials: Option<Value>,
    pub(crate) profiles: Vec<ProviderProfileSummary>,
    pub(crate) loading_data: bool,
    /// Why the last `/api/config` load failed, shown instead of a guessed value.
    pub(crate) config_error: Option<String>,

    // Connectors: the operator's MCP servers
    pub(crate) connectors: connectors::ConnectorsState,

    // Server -> Computers (remote servers only)
    pub(crate) devices: devices::DevicesState,

    // Server -> Move data: the dialog, while it is open
    pub(crate) move_data: Option<move_data::MoveData>,

    // Server -> Version
    pub(crate) update_status: Option<UpdateStatusSnapshot>,
    pub(crate) update_busy: bool,
    /// A check for updates is running (the version row says so).
    pub(crate) update_checking: bool,
    pub(crate) update_feedback: Option<(String, bool)>,

    // Desktop updates are independent of the connected server.
    pub(crate) desktop_release: Option<crate::desktop_updates::DesktopRelease>,
    pub(crate) desktop_update_busy: bool,
    pub(crate) desktop_update_downloading: bool,
    pub(crate) desktop_update_checked: bool,
    pub(crate) desktop_update_feedback: Option<(String, bool)>,

    // Providers -> Auto-detected CLIs (`None` until the first load)
    pub(crate) cli_providers: Option<Result<Vec<CliProviderStatus>, String>>,
    pub(crate) cli_providers_loading: bool,
    pub(crate) cli_providers_feedback: Option<(String, bool)>,

    // Providers -> API keys (a key's form opens as `connectors.panel`)
    pub(crate) credential_inputs: HashMap<String, Entity<InputState>>,
    pub(crate) pending_clear_credential_inputs: Vec<String>,
    /// Whether the add/replace dialog is open, and what it shows (kept while it fades out).
    dialog_open: bool,
    dialog_kind: Option<dialogs::SettingsDialog>,
    pub(crate) saving_credentials: bool,
    pub(crate) credentials_feedback: Option<(String, bool)>,
    /// Providers: the accounts opened to every quota window, by [`providers::Account::key`].
    pub(crate) expanded_accounts: std::collections::HashSet<String>,

    // Providers -> OpenRouter OAuth
    pub(crate) oauth_session: Option<OAuthSessionState>,
    pub(crate) oauth_busy: bool,
    pub(crate) subscription_sign_in: Option<subscription_oauth::SubscriptionSignIn>,
    pub(crate) subscription_sign_in_busy: bool,
    oauth_task: Option<gpui::Task<()>>,
    oauth_cancel_tx: Option<tokio::sync::oneshot::Sender<()>>,

    pub(crate) page_scroll: gpui::ScrollHandle,
    #[cfg(feature = "visual-snapshot")]
    snapshot_scroll_to_bottom: bool,

    was_on_settings: bool,
    models_visit: Option<u64>,
    last_connection_generation: u64,
    loaded_for_generation: Option<u64>,
    metrics: Entity<crate::views::metrics::MetricsPanel>,
    _subscriptions: Vec<Subscription>,
}

impl SettingsView {
    pub fn new(app_state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut credential_inputs = HashMap::new();
        let mut subscriptions = Vec::new();
        for field in [
            "openrouter_api_key",
            "vercel_api_key",
            "gemini_api_key",
            "tinyfish_api_key",
            "typesafe_api_key",
        ] {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Paste your key")
                    .masked(true)
            });
            // A key field shows its Save button once something is typed in it.
            subscriptions.push(cx.subscribe(&input, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }));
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
            this.refresh_models_on_entry(cx);
            if on_settings || next_gen != prev_gen {
                cx.notify();
            }
        });

        subscriptions.push(sub);
        let metrics = cx.new(|cx| crate::views::metrics::MetricsPanel::new(app_state.clone(), cx));
        let connectors = connectors::ConnectorsState::new(window, cx);
        let mut view = Self {
            app_state,
            config: None,
            server_host: None,
            credentials: None,
            profiles: Vec::new(),
            loading_data: false,
            config_error: None,
            connectors,
            devices: Default::default(),
            move_data: None,
            update_status: None,
            update_busy: false,
            update_checking: false,
            update_feedback: None,
            desktop_release: None,
            desktop_update_busy: false,
            desktop_update_downloading: false,
            desktop_update_checked: false,
            desktop_update_feedback: None,
            cli_providers: None,
            cli_providers_loading: false,
            cli_providers_feedback: None,
            credential_inputs,
            pending_clear_credential_inputs: Vec::new(),
            dialog_open: false,
            dialog_kind: None,
            saving_credentials: false,
            credentials_feedback: None,
            expanded_accounts: Default::default(),
            oauth_session: None,
            oauth_busy: false,
            subscription_sign_in: None,
            subscription_sign_in_busy: false,
            oauth_task: None,
            oauth_cancel_tx: None,
            page_scroll: gpui::ScrollHandle::new(),
            #[cfg(feature = "visual-snapshot")]
            snapshot_scroll_to_bottom: false,
            was_on_settings: initial_on_settings,
            models_visit: None,
            last_connection_generation: initial_gen,
            loaded_for_generation: None,
            metrics,
            _subscriptions: subscriptions,
        };

        if initial_api_ready && initial_on_settings {
            view.loaded_for_generation = Some(initial_gen);
            view.reload_all(cx);
        }
        view.refresh_models_on_entry(cx);
        view.start_connectors_refresh(cx);
        view.start_devices_refresh(cx);
        view.check_desktop_updates(cx);

        #[cfg(feature = "visual-snapshot")]
        if let Some(fixture) = snapshot::current() {
            if let Some(config) = fixture.config {
                view.config = Some(config);
            }
            view.config_error = fixture.config_error;
            view.snapshot_scroll_to_bottom = fixture.scroll_to_bottom;
            view.connectors.list = fixture
                .connectors
                .map(|loaded| loaded.and_then(|value| connectors::parse_connectors(&value)));
            if let Some(presets) = fixture.connector_presets {
                view.connectors.presets = connectors::parse_presets(&presets);
            }
            view.connectors.panel = fixture.connector_panel;
            view.connectors.confirm_remove = fixture.connector_removing;
            view.connectors.client_form = fixture
                .connector_client_form
                .map(|name| view.connectors.client_form_for(name));
            if let Some(auth) = fixture.server_auth {
                view.connectors.custom_auth = auth;
            }
            // The edit dialog opens with the server's address filled in.
            if let Some(connectors::Panel::Edit(name)) = view.connectors.panel.clone()
                && let Some(url) = view.connectors.connector(&name).map(|c| c.url.clone())
            {
                view.connectors
                    .url_input
                    .update(cx, |input, cx| input.set_value(url, window, cx));
            }
            if let Some(clis) = fixture.cli_providers {
                view.cli_providers = Some(clis);
            }
            if let Some(credentials) = fixture.credentials {
                view.credentials = Some(credentials);
            }
            if let Some(profiles) = fixture.profiles {
                view.profiles = profiles;
            }
            view.expanded_accounts = fixture.expanded_accounts.into_iter().collect();
            if let Some(update_status) = fixture.update_status {
                view.update_status = Some(update_status);
            }
            if let Some(devices) = fixture.devices {
                view.devices.blocked = devices::parse_blocked(&devices);
                view.devices.list = Some(devices::parse_devices(&devices));
            }
            if let Some(requests) = fixture.pair_requests {
                view.devices.requests = devices::parse_pair_requests(&requests);
            }
            view.move_data = fixture.move_data.map(move_data::from_fixture);
            view.notify_background_move(window.window_handle(), cx);
            view.devices.new_code = fixture.connect_code.map(|code| devices::NewConnectCode {
                code,
                made_at: std::time::Instant::now(),
                expires_in_secs: 900,
                copied: false,
            });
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

    pub(crate) fn check_desktop_updates(&mut self, cx: &mut Context<Self>) {
        if self.desktop_update_busy {
            return;
        }
        self.desktop_update_busy = true;
        self.desktop_update_downloading = false;
        self.desktop_update_feedback = None;
        self.spawn_api(cx, crate::desktop_updates::check(), |view, result, _| {
            view.desktop_update_busy = false;
            match result {
                Ok(release) => {
                    view.desktop_update_checked = true;
                    view.desktop_release = release;
                }
                Err(error) => {
                    view.desktop_update_checked = false;
                    view.desktop_release = None;
                    view.desktop_update_feedback = Some((
                        format!("Could not check for desktop updates: {error:#}"),
                        true,
                    ));
                }
            }
        });
        cx.notify();
    }

    pub(crate) fn download_desktop_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.desktop_update_busy {
            return;
        }
        let Some(release) = self.desktop_release.clone() else {
            return;
        };
        self.desktop_update_busy = true;
        self.desktop_update_downloading = true;
        self.desktop_update_feedback = None;
        let window = window.window_handle();
        let version = release.version.clone();
        self.spawn_api(
            cx,
            async move { crate::desktop_updates::download(&release).await },
            move |view, result, cx| {
                let path = match result {
                    Ok(path) => path,
                    Err(error) => {
                        view.desktop_update_busy = false;
                        view.desktop_update_feedback =
                            Some((format!("Could not download desktop update: {error:#}"), true));
                        return;
                    }
                };
                let weak = cx.weak_entity();
                let confirmation = window.update(cx, |_, window, cx| {
                    let answer = window.prompt(
                        gpui::PromptLevel::Warning,
                        "Continue with the desktop update?",
                        Some("Save any open edits. RushDino will restart if it can install the update here."),
                        &["Continue update", "Cancel"],
                        cx,
                    );
                    cx.spawn(async move |cx| {
                        let confirmed = answer.await == Ok(0);
                        let _ = weak.update(cx, |view, cx| {
                            if confirmed {
                                view.install_desktop_update(path, version, cx);
                            } else {
                                view.desktop_update_busy = false;
                                cx.notify();
                            }
                        });
                    }).detach();
                });
                if confirmation.is_err() {
                    view.desktop_update_busy = false;
                    view.desktop_update_feedback =
                        Some(("Could not open the restart confirmation. Try again.".into(), true));
                }
            },
        );
        cx.notify();
    }

    fn install_desktop_update(
        &mut self,
        path: tempfile::TempPath,
        version: String,
        cx: &mut Context<Self>,
    ) {
        self.spawn_api(
            cx,
            async move {
                tokio::task::spawn_blocking(move || crate::desktop_install::install(path, &version))
                    .await
            },
            |view, result, cx| {
                view.desktop_update_busy = false;
                match result {
                    Ok(Ok(crate::desktop_install::InstallOutcome::Restart)) => cx.quit(),
                    Ok(Ok(crate::desktop_install::InstallOutcome::Downloaded(path))) => {
                        view.desktop_update_feedback = Some((
                            format!(
                                "Update downloaded to {}. Open it to install the new version.",
                                path.display()
                            ),
                            false,
                        ));
                    }
                    Ok(Err(error)) => {
                        view.desktop_update_feedback =
                            Some((format!("Could not install desktop update: {error:#}"), true))
                    }
                    Err(error) => {
                        view.desktop_update_feedback =
                            Some((format!("Desktop update failed: {error}"), true))
                    }
                }
            },
        );
    }

    /// Hides the success note in `slot` after [`NOTE_HIDE_AFTER`], unless by then it shows
    /// something else. An error note is left alone: it stays until the next action.
    pub(crate) fn hide_note_later(&mut self, slot: NoteSlot, cx: &mut Context<Self>) {
        let Some(Some((shown, false))) = slot(self).map(|note| note.clone()) else {
            return;
        };
        self.after_note_time(cx, move |view| {
            if let Some(note) = slot(view)
                && note
                    .as_ref()
                    .is_some_and(|(message, is_error)| !is_error && *message == shown)
            {
                *note = None;
            }
        });
    }

    /// Runs `hide` after [`NOTE_HIDE_AFTER`], then redraws. `hide` checks that what it hides
    /// is still the thing that finished.
    pub(crate) fn after_note_time(
        &self,
        cx: &mut Context<Self>,
        hide: impl FnOnce(&mut Self) + 'static,
    ) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(NOTE_HIDE_AFTER).await;
            let _ = this.update(cx, |view, cx| {
                hide(view);
                cx.notify();
            });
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
        self.server_host = None;
        self.credentials = None;
        self.profiles.clear();
        self.loading_data = false;
        self.config_error = None;
        self.connectors.reset();
        self.devices = Default::default();
        self.update_status = None;
        self.update_busy = false;
        self.update_checking = false;
        self.update_feedback = None;
        self.cli_providers = None;
        self.cli_providers_loading = false;
        self.cli_providers_feedback = None;
        self.saving_credentials = false;
        self.credentials_feedback = None;
        self.oauth_session = None;
        self.oauth_busy = false;
        self.subscription_sign_in = None;
        self.subscription_sign_in_busy = false;
    }

    pub(crate) fn reload_all(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        let conn_gen = self.last_connection_generation;
        self.loading_data = true;
        self.refresh_connectors(cx);
        if devices::devices_visible(self.app_state.read(cx)) {
            self.refresh_devices(cx);
        }

        self.spawn_api(
            cx,
            async move {
                tokio::join!(
                    api.get_config(),
                    api.get_credentials(),
                    api.list_profiles(),
                    api.get_version_status(),
                    api.get_server_host(),
                )
            },
            move |view, (config_res, creds_res, profiles_res, update_res, host_res), _| {
                if view.last_connection_generation != conn_gen {
                    return;
                }
                view.loading_data = false;
                match config_res {
                    Ok(cfg) => {
                        view.config_error = None;
                        view.config = Some(cfg);
                    }
                    Err(err) => view.config_error = Some(err.message),
                }
                if let Ok(creds) = creds_res {
                    view.credentials = Some(creds);
                }
                if let Ok(profiles) = profiles_res {
                    view.profiles = profiles;
                }
                if let Ok(status) = update_res {
                    view.update_status = Some(status);
                }
                view.server_host = host_res.ok();
            },
        );
    }

    fn refresh_models_on_entry(&mut self, cx: &mut Context<Self>) {
        if entered_models(&mut self.models_visit, self.app_state.read(cx)) {
            self.refresh_models(cx);
        }
    }

    fn refresh_models(&mut self, cx: &mut Context<Self>) {
        if self.app_state.read(cx).server_is_remote() {
            self.app_state.update(cx, |state, cx| {
                state.refresh_health(cx);
                state.refresh_usage(cx);
            });
        } else {
            self.refresh_cli_providers_and_usage(cx);
        }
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
                    Err(err) if matches!(view.cli_providers, Some(Ok(_))) => {
                        view.cli_providers_feedback = Some((err.message, true));
                    }
                    Err(err) => view.cli_providers = Some(Err(err.message)),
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
        self.update_checking = true;
        self.update_feedback = None;
        self.spawn_api(
            cx,
            async move { api.post_version_check().await },
            |view, res, cx| {
                view.update_busy = false;
                view.update_checking = false;
                match res {
                    Ok(status) => {
                        let msg = if let Some(staged) = status.staged.as_ref() {
                            format!("Update v{} staged and ready.", staged.version)
                        } else {
                            "No newer stable release is available.".to_owned()
                        };
                        view.update_status = Some(status);
                        view.update_feedback = Some((msg, false));
                        view.hide_note_later(|v| Some(&mut v.update_feedback), cx);
                    }
                    Err(err) => {
                        view.update_feedback = Some((err.message, true));
                    }
                }
            },
        );
        cx.notify();
    }

    /// Installs the staged server update: the managed launcher restarts the server on the new
    /// version and the app reconnects on its own.
    pub(crate) fn install_server_update(&mut self, cx: &mut Context<Self>) {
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
            async move {
                api.post_version_upgrade().await?;
                // The server may already be restarting; the request stands either way.
                Ok::<_, crate::client::ApiError>(api.get_version_status().await.ok())
            },
            |view, res, _| {
                view.update_busy = false;
                match res {
                    Ok(status) => {
                        match status {
                            Some(status) => view.update_status = Some(status),
                            None => {
                                if let Some(status) = view.update_status.as_mut() {
                                    status.apply_requested = true;
                                }
                            }
                        }
                        view.update_feedback = Some((
                            "Installing. The server restarts and RushDino reconnects on its own."
                                .to_owned(),
                            false,
                        ));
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
                self.credentials_feedback =
                    Some(("Enter a key value before saving.".to_owned(), true));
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
                            view.close_key_dialog(&field_owned);
                            view.pending_clear_credential_inputs.push(field_owned);
                            view.credentials_feedback =
                                Some(("Credentials updated.".to_owned(), false));
                            view.hide_note_later(|v| Some(&mut v.credentials_feedback), cx);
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
                        view.close_key_dialog(&field_owned);
                        view.pending_clear_credential_inputs.push(field_owned);
                        view.credentials_feedback =
                            Some(("Credentials updated.".to_owned(), false));
                        view.hide_note_later(|v| Some(&mut v.credentials_feedback), cx);
                        view.app_state.update(cx, |s, cx| s.refresh_usage(cx));
                    }
                    Err(err) => {
                        view.credentials_feedback = Some((err.message, true));
                    }
                }
            },
        );
    }

    /// A saved key closes the dialog it was typed in.
    fn close_key_dialog(&mut self, field: &str) {
        if matches!(self.connectors.panel, Some(connectors::Panel::Key(open)) if open == field) {
            self.connectors.panel = None;
        }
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
                            view.after_note_time(cx, move |view| {
                                if view.oauth_session.as_ref().is_some_and(|active| {
                                    active.session_id == expected_sid
                                        && active.status == "connected"
                                }) {
                                    view.oauth_session = None;
                                }
                            });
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
        if std::mem::take(&mut self.connectors.clear_server_inputs) {
            for input in [
                self.connectors.name_input.clone(),
                self.connectors.url_input.clone(),
                self.connectors.key_input.clone(),
            ] {
                input.update(cx, |input, cx| input.set_value("", window, cx));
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
        self.sync_dialog(window, cx);

        let rush = *cx.rush_theme();
        let active_section = self.app_state.read(cx).active_settings_section;

        // Pairing codes waiting for an answer show as a count on Server.
        let waiting_computers = if devices::devices_visible(self.app_state.read(cx)) {
            self.devices.requests.len()
        } else {
            0
        };
        let nav_row = |id: &'static str,
                       kind: SettingsSectionKind,
                       label: &'static str,
                       icon: Icon,
                       count: usize| {
            let selected = active_section == kind;
            h_flex()
                .id(id)
                .w_full()
                .h(NAV_ROW_HEIGHT)
                .px_2p5()
                .gap_2p5()
                .items_center()
                .rounded(RADIUS_SM)
                .cursor_pointer()
                .text_size(TYPE_SECONDARY)
                .line_height(px(18.0))
                .when(selected, |this| {
                    this.bg(rush.selection)
                        .text_color(rush.text)
                        .font_weight(gpui::FontWeight::MEDIUM)
                })
                .when(!selected, |this| {
                    this.text_color(rush.text_muted)
                        .hover(|s| s.bg(rush.fill).text_color(rush.text))
                        .active(|s| s.bg(rush.selection))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    match kind {
                        SettingsSectionKind::Connectors | SettingsSectionKind::McpServers => {
                            this.refresh_connectors(cx)
                        }
                        SettingsSectionKind::Server
                            if devices::devices_visible(this.app_state.read(cx)) =>
                        {
                            this.refresh_devices(cx)
                        }
                        _ => {}
                    }
                    // A key's form or a connector's panel closes with its page.
                    this.connectors.panel = None;
                    this.app_state.update(cx, |s, cx| {
                        s.navigate_settings(kind, cx);
                    });
                    cx.notify();
                }))
                .child(icon.size(px(16.0)).flex_shrink_0().text_color(if selected {
                    rush.text
                } else {
                    rush.icon
                }))
                .child(div().flex_1().min_w_0().truncate().child(label))
                .when(count > 0, |this| {
                    this.child(
                        div()
                            .flex_shrink_0()
                            .min_w(px(18.0))
                            .h(px(18.0))
                            .px_1()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(9.0))
                            .bg(rush.accent)
                            .text_color(rush.on_accent)
                            .text_size(TYPE_MICRO)
                            .line_height(px(18.0))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(count.to_string()),
                    )
                })
        };

        // Header band with the "Settings" title, then a flat list of nav rows whose labels line
        // up with the title and whose rows line up with the rail's buttons. Providers first: it is
        // what chat needs.
        let nav_list = v_flex()
            .w_full()
            .px_2()
            .pt(NAV_LIST_TOP)
            .pb_3()
            .gap(NAV_ROW_GAP)
            .child(nav_row(
                "settings-nav-providers",
                SettingsSectionKind::Providers,
                "Providers",
                Icon::new(IconName::Cpu),
                0,
            ))
            .child(nav_row(
                "settings-nav-connectors",
                SettingsSectionKind::Connectors,
                "Connectors",
                Icon::new(KitIcon::Plug),
                0,
            ))
            .child(nav_row(
                "settings-nav-mcp-servers",
                SettingsSectionKind::McpServers,
                "MCP servers",
                Icon::new(KitIcon::Blocks),
                0,
            ))
            .child(nav_row(
                "settings-nav-usage",
                SettingsSectionKind::Usage,
                "Usage",
                Icon::new(IconName::ChartPie),
                0,
            ))
            .child(nav_row(
                "settings-nav-server",
                SettingsSectionKind::Server,
                "Server",
                Icon::new(KitIcon::Server),
                waiting_computers,
            ))
            .child(nav_row(
                "settings-nav-app",
                SettingsSectionKind::App,
                "App",
                Icon::new(KitIcon::SlidersHorizontal),
                0,
            ));

        let sidebar = v_flex()
            .id("settings-subnav")
            .w(px(crate::theme::PAGE_SIDEBAR_WIDTH))
            .h_full()
            .flex_shrink_0()
            .child(
                crate::theme::toolbar_title(crate::shell::window_drag(
                    h_flex().id("settings-subnav-header"),
                ))
                .h(crate::shell::WINDOW_HEADER_HEIGHT)
                .flex_shrink_0()
                .pl(crate::shell::row_start(
                    px(16.0),
                    self.app_state.read(cx),
                    window,
                ))
                .pr_4()
                .items_center()
                .text_color(rush.text)
                .child("Settings"),
            )
            .child(nav_list);

        let page_content = match active_section {
            SettingsSectionKind::Providers => providers::render_providers_section(self, &rush, cx),
            SettingsSectionKind::Connectors => {
                connectors::render_connectors_section(self, &rush, cx)
            }
            SettingsSectionKind::McpServers => {
                mcp_servers::render_mcp_servers_section(self, &rush, cx)
            }
            SettingsSectionKind::Usage => self.metrics.clone().into_any_element(),
            SettingsSectionKind::Server => server::render_server_section(self, &rush, cx),
            SettingsSectionKind::App => app::render_app_section(self, &rush, cx),
        };

        #[cfg(feature = "visual-snapshot")]
        if self.snapshot_scroll_to_bottom {
            self.page_scroll.scroll_to_bottom();
        }

        let padding = crate::theme::page_content_padding(window);
        let page = rush
            .work_panel(div())
            .id("settings-page-scroll")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&self.page_scroll)
            .vertical_scrollbar(&self.page_scroll)
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(688.0))
                    .mx_auto()
                    .px(padding)
                    .pb(padding)
                    // The page's blank top drags the window; it scrolls away with the page.
                    .child(
                        crate::shell::window_drag(div().id("settings-page-top"))
                            .w_full()
                            .h(padding)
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

        let move_overlay = move_data::render_move_overlay(self, &rush, cx);
        h_flex()
            .size_full()
            .relative()
            .child(sidebar)
            .child(page)
            .children(move_overlay)
    }
}
