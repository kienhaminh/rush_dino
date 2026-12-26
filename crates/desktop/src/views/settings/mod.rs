mod app;
pub(crate) mod background;
mod components;
pub use components::{settings_group, settings_row};
mod connectors;
mod dialogs;
mod providers;
mod retention;
mod sandbox;
mod server;
#[cfg(feature = "visual-snapshot")]
pub mod snapshot;
pub(crate) mod usage;

#[cfg(test)]
mod connectors_tests;
#[cfg(test)]
mod sandbox_tests;
#[cfg(test)]
mod settings_tests;

use providers::{cli_install, subscription_oauth};
use server::{devices, export_chats, move_data};
use std::collections::HashMap;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement, IntoElement, ParentElement,
    Render, StatefulInteractiveElement, Styled, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Icon, IconName, h_flex,
    input::{InputEvent, InputState},
    scroll::ScrollableElement as _,
    v_flex,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::client::openrouter_oauth::OpenRouterCallbackListener;
use crate::models::{CliProviderStatus, ProviderProfileSummary};
use crate::state::{AppState, NavSection, SettingsSectionKind};
use crate::theme::TypeScale as _;
use crate::theme::{ActiveRushTheme, NOTE_HIDE_AFTER, TYPE_MICRO};
use gpui_kit_assets::IconName as KitIcon;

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

pub(crate) use crate::state::{ConnectionChange, classify_connection_change};

// A visit ends when Providers closes or the connection drops. Record it before
// issuing requests so their AppState notifications cannot trigger a refresh loop.
fn entered_providers(previous: &mut Option<u64>, state: &AppState) -> bool {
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

    retention: retention::RetentionState,

    // Server -> Computers (remote servers only)
    pub(crate) devices: devices::DevicesState,

    // Sandbox: undoing bots' runs and what bots were allowed beyond their turn
    pub(crate) sandbox: sandbox::SandboxState,

    // Background: heartbeat, deterministic watchdog, goals, and Board follow-ups
    pub(crate) background: background::BackgroundState,

    // Server -> Move data: the dialog, while it is open
    pub(crate) move_data: Option<move_data::MoveData>,
    /// The Export chats dialog, while it is open.
    pub(crate) export_chats: Option<export_chats::ExportChats>,

    // Server -> Version lives in `AppState.updates`, shared with the footer's update button.

    // App -> Version: the desktop update lives in `AppState.updates` too.

    // Providers -> Auto-detected CLIs (`None` until the first load)
    pub(crate) cli_providers: Option<Result<Vec<CliProviderStatus>, String>>,
    pub(crate) cli_providers_loading: bool,
    /// A look for CLIs was asked for while one was under way: look again once it ends.
    pub(crate) cli_providers_again: bool,
    pub(crate) cli_providers_feedback: Option<(String, bool)>,
    /// The CLI install running on the server, or the last one that failed.
    pub(crate) cli_install: Option<cli_install::CliInstall>,
    /// The install or sign-in dialog a CLI row opened, and whether its command was copied.
    pub(crate) cli_dialog: Option<cli_install::CliDialog>,
    pub(crate) cli_command_copied: bool,
    /// A CLI's own sign-in started from its dialog, while the dialog shows it.
    pub(crate) cli_sign_in: Option<cli_install::CliSignIn>,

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
    add_subscription: Option<subscription_oauth::AddSubscription>,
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
    last_server_identity: Option<crate::state::ServerIdentity>,
    loaded_for_generation: Option<u64>,
    usage: Entity<usage::UsagePanel>,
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

        let (initial_gen, initial_identity, initial_api_ready, initial_on_settings) = {
            let s = app_state.read(cx);
            (
                s.connection_generation,
                s.server_identity(),
                s.api.is_some(),
                s.active_section == NavSection::Settings,
            )
        };

        let sub = cx.observe(&app_state, |this, state, cx| {
            let (next_gen, next_identity, api_ready, on_settings) = {
                let s = state.read(cx);
                (
                    s.connection_generation,
                    s.server_identity(),
                    s.api.is_some(),
                    s.active_section == NavSection::Settings,
                )
            };
            let prev_gen = this.last_connection_generation;
            let change = classify_connection_change(
                prev_gen,
                next_gen,
                this.last_server_identity.as_ref(),
                next_identity.as_ref(),
            );
            match change {
                ConnectionChange::SwitchedServer => {
                    this.last_server_identity = next_identity.clone();
                    this.last_connection_generation = next_gen;
                    this.loaded_for_generation = None;
                    this.reset_cached_server_data();
                    this.hydrate_from_cache(next_identity.as_ref(), cx);
                }
                ConnectionChange::ReconnectedSameServer => {
                    this.last_connection_generation = next_gen;
                    this.loaded_for_generation = None;
                    this.clear_in_flight_flags();
                }
                ConnectionChange::None => {}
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
            if on_settings || change != ConnectionChange::None {
                cx.notify();
            }
        });

        subscriptions.push(sub);
        let usage = cx.new(|cx| usage::UsagePanel::new(app_state.clone(), cx));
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
            retention: Default::default(),
            sandbox: Default::default(),
            background: Default::default(),
            move_data: None,
            export_chats: None,
            cli_providers: None,
            cli_providers_loading: false,
            cli_providers_again: false,
            cli_providers_feedback: None,
            cli_install: None,
            cli_dialog: None,
            cli_command_copied: false,
            cli_sign_in: None,
            credential_inputs,
            pending_clear_credential_inputs: Vec::new(),
            dialog_open: false,
            dialog_kind: None,
            saving_credentials: false,
            credentials_feedback: None,
            expanded_accounts: Default::default(),
            oauth_session: None,
            oauth_busy: false,
            add_subscription: None,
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
            last_server_identity: initial_identity.clone(),
            loaded_for_generation: None,
            usage,
            _subscriptions: subscriptions,
        };

        view.hydrate_from_cache(initial_identity.as_ref(), cx);

        if initial_api_ready && initial_on_settings {
            view.loaded_for_generation = Some(initial_gen);
            view.reload_all(cx);
        }
        view.refresh_models_on_entry(cx);
        view.start_connectors_refresh(cx);
        view.start_devices_refresh(cx);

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
            view.cli_dialog = fixture.cli_dialog.map(|(id, install)| {
                if install {
                    cli_install::CliDialog::Install(id.to_owned())
                } else {
                    cli_install::CliDialog::SignIn(id.to_owned())
                }
            });
            view.cli_install =
                fixture
                    .cli_install
                    .map(|(cli, state, message)| cli_install::CliInstall {
                        id: "fixture".to_owned(),
                        cli: cli.to_owned(),
                        state: state.to_owned(),
                        message: Some(message.to_owned()),
                    });
            view.cli_sign_in = fixture.cli_sign_in.map(|session| cli_install::CliSignIn {
                token: 0,
                cli: session.cli.clone(),
                session: Some(session),
                code_input: cx.new(|cx| {
                    InputState::new(window, cx).placeholder("Paste the code from the sign-in page")
                }),
                busy: false,
                error: None,
            });
            if let Some(credentials) = fixture.credentials {
                view.credentials = Some(credentials);
            }
            if let Some(profiles) = fixture.profiles {
                view.profiles = profiles;
            }
            view.expanded_accounts = fixture.expanded_accounts.into_iter().collect();
            if let Some((kind, name)) = fixture.add_subscription
                && let Some(provider) = providers::PROVIDERS.into_iter().find(|p| p.kind == kind)
            {
                view.open_add_subscription(provider, window, cx);
                if let Some(form) = &view.add_subscription {
                    form.input
                        .update(cx, |input, cx| input.set_value(name, window, cx));
                }
            }
            if let Some((label, catches_redirect)) = fixture.subscription_sign_in {
                let input = cx.new(|cx| InputState::new(window, cx));
                view.subscription_sign_in = Some(subscription_oauth::SubscriptionSignIn::waiting(
                    label,
                    catches_redirect,
                    input,
                ));
            }
            if let Some(update_status) = fixture.update_status {
                view.app_state
                    .update(cx, |s, _| s.updates.server_status = Some(update_status));
            }
            if let Some(devices) = fixture.devices {
                view.devices.blocked = devices::parse_blocked(&devices);
                view.devices.list = Some(devices::parse_devices(&devices));
            }
            if let Some(requests) = fixture.pair_requests {
                view.devices.requests = devices::parse_pair_requests(&requests);
            }
            if let Some(checkpoints) = fixture.checkpoints {
                view.sandbox.checkpoints = Some(sandbox::parse_checkpoints(&checkpoints));
            }
            if let Some(grants) = fixture.grants {
                view.sandbox.grants = Some(sandbox::parse_grants(&grants));
            }
            view.sandbox.confirm_undo = fixture.checkpoint_undoing;
            view.move_data = fixture.move_data.map(move_data::from_fixture);
            view.export_chats = fixture.export_chats.map(export_chats::from_fixture);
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

    fn clear_in_flight_flags(&mut self) {
        self.cancel_oauth_background();
        self.loading_data = false;
        self.connectors.loading = false;
        self.devices.clear_loading();
        self.retention.clear_busy();
        self.sandbox.loading = false;
        self.background.loading = false;
        self.cli_providers_loading = false;
        self.cli_providers_again = false;
    }

    fn hydrate_from_cache(
        &mut self,
        identity: Option<&crate::state::ServerIdentity>,
        cx: &mut Context<Self>,
    ) {
        #[cfg(feature = "visual-snapshot")]
        if snapshot::current().is_some() {
            return;
        }
        let Some(entry) = identity.and_then(crate::client::settings_cache::load_entry) else {
            return;
        };
        if let Some(cfg) = entry.config {
            if let Ok(policy) = background::parse_runtime_policy(&cfg) {
                self.background.policy = Some(Ok(policy));
            }
            self.config = Some(cfg);
        }
        if let Some(host) = entry.server_host {
            self.server_host = Some(host);
        }
        if let Some(creds) = entry.credentials {
            self.credentials = Some(creds);
        }
        if let Some(profiles) = entry.profiles {
            self.profiles = profiles;
        }
        if let Some(clis) = entry.cli_providers {
            self.cli_providers = Some(Ok(clis));
        }
        if let Some(subs) = entry.subscriptions
            && self.app_state.read(cx).subscriptions.is_empty()
        {
            self.app_state.update(cx, |s, _| {
                if s.subscriptions.is_empty() {
                    s.subscriptions = subs;
                }
            });
        }
        if let Some(val) = entry.connectors_status
            && let Ok(list) = connectors::parse_connectors(&val)
        {
            self.connectors.list = Some(Ok(list));
        }
        if let Some(val) = entry.connectors_presets {
            self.connectors.presets = connectors::parse_presets(&val);
        }
        if let Some(val) = entry.devices
            && let Ok(list) = devices::parse_devices(&val)
        {
            self.devices.list = Some(Ok(list));
            self.devices.blocked = devices::parse_blocked(&val);
        }
        if let Some(val) = entry.pair_requests {
            self.devices.requests = devices::parse_pair_requests(&val);
        }
        if let Some(val) = entry.sandbox_checkpoints
            && let Ok(list) = sandbox::parse_checkpoints(&val)
        {
            self.sandbox.checkpoints = Some(Ok(list));
        }
        if let Some(val) = entry.sandbox_grants
            && let Ok(list) = sandbox::parse_grants(&val)
        {
            self.sandbox.grants = Some(Ok(list));
        }
        if let Some(val) = entry.background_status
            && let Ok(status) = background::parse_status(&val)
        {
            self.background.status = Some(Ok(status));
        }
        if let Some(val) = entry.heartbeat_settings
            && let Ok(settings) = background::parse_settings(&val)
        {
            self.background.settings = Some(Ok(settings));
        }
        if let Some(policy) = entry.task_retention {
            self.retention.hydrate(policy);
        }
    }

    pub(crate) fn persist_settings_cache(
        &self,
        cx: &gpui::App,
        mutate: impl FnOnce(&mut crate::client::settings_cache::CachedSettingsEntry),
    ) {
        #[cfg(feature = "visual-snapshot")]
        if snapshot::current().is_some() {
            return;
        }
        let state = self.app_state.read(cx);
        let Some(identity) = state.server_identity() else {
            return;
        };
        let rt = state.runtime().clone();
        crate::client::settings_cache::update_entry(&identity, rt.handle(), mutate);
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
        self.retention = Default::default();
        self.sandbox = Default::default();
        self.background = Default::default();
        self.cli_providers = None;
        self.cli_providers_loading = false;
        self.cli_providers_again = false;
        self.cli_providers_feedback = None;
        self.cli_install = None;
        self.cli_dialog = None;
        self.cli_sign_in = None;
        self.saving_credentials = false;
        self.credentials_feedback = None;
        self.oauth_session = None;
        self.oauth_busy = false;
        self.add_subscription = None;
        self.subscription_sign_in = None;
        self.subscription_sign_in_busy = false;
    }

    pub(crate) fn reload_all(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        let conn_gen = self.last_connection_generation;
        self.loading_data = true;
        self.app_state.update(cx, |s, cx| s.refresh_updates(cx));
        self.refresh_connectors(cx);
        if devices::devices_visible(self.app_state.read(cx)) {
            self.refresh_devices(cx);
        }
        self.refresh_sandbox(cx);
        self.refresh_background_with_config(false, cx);
        self.load_retention(cx);

        self.spawn_api(
            cx,
            async move {
                tokio::join!(
                    api.get_config(),
                    api.get_credentials(),
                    api.list_profiles(),
                    api.get_server_host(),
                )
            },
            move |view, (config_res, creds_res, profiles_res, host_res), cx| {
                if view.last_connection_generation != conn_gen {
                    return;
                }
                view.loading_data = false;
                let mut cached_cfg = None;
                let mut cached_creds = None;
                let mut cached_profiles = None;
                let mut cached_host = None;
                match config_res {
                    Ok(cfg) => {
                        view.config_error = None;
                        view.background.policy = crate::models::keep_loaded(
                            view.background.policy.take(),
                            background::parse_runtime_policy(&cfg),
                        );
                        cached_cfg = Some(cfg.clone());
                        view.config = Some(cfg);
                    }
                    Err(err) => {
                        if view.config.is_none() {
                            view.config_error = Some(err.message);
                        }
                    }
                }
                if let Ok(creds) = creds_res {
                    cached_creds = Some(creds.clone());
                    view.credentials = Some(creds);
                }
                if let Ok(profiles) = profiles_res {
                    cached_profiles = Some(profiles.clone());
                    view.profiles = profiles;
                }
                if let Ok(host) = host_res {
                    cached_host = Some(host.clone());
                    view.server_host = Some(host);
                }
                if cached_cfg.is_some()
                    || cached_creds.is_some()
                    || cached_profiles.is_some()
                    || cached_host.is_some()
                {
                    view.persist_settings_cache(cx, |entry| {
                        if let Some(cfg) = cached_cfg {
                            entry.config = Some(cfg);
                        }
                        if let Some(creds) = cached_creds {
                            entry.set_credentials(&creds);
                        }
                        if let Some(profiles) = cached_profiles {
                            entry.profiles = Some(profiles);
                        }
                        if let Some(host) = cached_host {
                            entry.server_host = Some(host);
                        }
                    });
                }
            },
        );
    }

    fn refresh_models_on_entry(&mut self, cx: &mut Context<Self>) {
        if entered_providers(&mut self.models_visit, self.app_state.read(cx)) {
            self.refresh_models(false, cx);
        }
    }

    /// Looks for the coding agent CLIs where the server runs (this computer or the server's
    /// machine) and reads usage again; a remote server's health too.
    fn refresh_models(&mut self, force: bool, cx: &mut Context<Self>) {
        if self.app_state.read(cx).server_is_remote() {
            self.app_state
                .update(cx, |state, cx| state.refresh_health(cx));
        }
        self.load_cli_providers_and_usage(force, cx);
    }

    pub(crate) fn refresh_cli_providers_and_usage(&mut self, cx: &mut Context<Self>) {
        self.load_cli_providers_and_usage(true, cx);
    }

    // Opening Providers uses the server cache. Only explicit checks and setup
    // completions need a fresh probe, even if they race a cached read.
    fn load_cli_providers_and_usage(&mut self, force: bool, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        if self.cli_providers_loading {
            self.cli_providers_again |= force;
            return;
        }
        let conn_gen = self.last_connection_generation;
        self.cli_providers_loading = true;
        self.cli_providers_again = false;
        self.cli_providers_feedback = None;
        cx.notify();

        self.spawn_api(
            cx,
            async move {
                if force {
                    api.refresh_cli_providers().await
                } else {
                    api.get_cli_providers().await
                }
            },
            move |view, res, cx| {
                if view.last_connection_generation != conn_gen {
                    return;
                }
                view.cli_providers_loading = false;
                match res {
                    Ok(clis) => {
                        let cached_clis = clis.clone();
                        view.cli_providers = Some(Ok(clis));
                        view.persist_settings_cache(cx, |entry| {
                            entry.cli_providers = Some(cached_clis);
                        });
                        view.settle_cli_install();
                    }
                    Err(err) if matches!(view.cli_providers, Some(Ok(_))) => {
                        view.cli_providers_feedback = Some((err.message, true));
                    }
                    Err(err) => view.cli_providers = Some(Err(err.message)),
                }
                view.app_state.update(cx, |s, cx| s.refresh_usage(cx));
                if std::mem::take(&mut view.cli_providers_again) {
                    view.refresh_cli_providers_and_usage(cx);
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
                            view.persist_settings_cache(cx, |entry| {
                                entry.set_credentials(&creds);
                            });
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
                        view.persist_settings_cache(cx, |entry| {
                            entry.set_credentials(&creds);
                        });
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

impl SettingsView {
    /// Opens one of the settings pages. Choosing one closes a connector's panel and refreshes what
    /// the page lists.
    fn select_section(&mut self, kind: SettingsSectionKind, cx: &mut Context<Self>) {
        match kind {
            SettingsSectionKind::Connectors | SettingsSectionKind::McpServers => {
                self.refresh_connectors(cx)
            }
            SettingsSectionKind::Server if devices::devices_visible(self.app_state.read(cx)) => {
                self.refresh_devices(cx)
            }
            SettingsSectionKind::Sandbox => self.refresh_sandbox(cx),
            SettingsSectionKind::Background => self.refresh_background(cx),
            _ => {}
        }
        self.connectors.panel = None;
        self.app_state
            .update(cx, |s, cx| s.navigate_settings(kind, cx));
        cx.notify();
    }

    /// The app sidebar's body while Settings shows: "Back to App", then the settings pages, Providers
    /// first (it is what chat needs). Pairing codes waiting for an answer count on Server.
    pub fn render_sidebar_nav(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let rush = cx.rush_theme().on_frame();
        let state = self.app_state.read(cx);
        let active = state.active_settings_section;
        let waiting_computers = if devices::devices_visible(state) {
            self.devices.requests.len()
        } else {
            0
        };
        let pages: [(SettingsSectionKind, &str, &str, Icon, usize); 7] = [
            (
                SettingsSectionKind::Providers,
                "settings-nav-providers",
                "Providers",
                Icon::new(IconName::Cpu),
                0,
            ),
            (
                SettingsSectionKind::Connectors,
                "settings-nav-connectors",
                "Connectors",
                Icon::new(KitIcon::Plug),
                0,
            ),
            (
                SettingsSectionKind::Usage,
                "settings-nav-usage",
                "Usage",
                Icon::new(IconName::ChartPie),
                0,
            ),
            (
                SettingsSectionKind::Background,
                "settings-nav-background",
                "Background",
                Icon::new(KitIcon::Activity),
                0,
            ),
            (
                SettingsSectionKind::Sandbox,
                "settings-nav-sandbox",
                "Sandbox",
                Icon::new(KitIcon::ShieldCheck),
                0,
            ),
            (
                SettingsSectionKind::Server,
                "settings-nav-server",
                "Server",
                Icon::new(KitIcon::Server),
                waiting_computers,
            ),
            (
                SettingsSectionKind::App,
                "settings-nav-app",
                "App",
                Icon::new(KitIcon::SlidersHorizontal),
                0,
            ),
        ];
        let app_state = self.app_state.clone();
        let back = crate::theme::sidebar_row("settings-nav-back", false, &rush)
            .on_click(move |_, _, cx| {
                app_state.update(cx, |s, cx| s.leave_settings(cx));
            })
            .child(Icon::new(IconName::ChevronLeft).size(crate::theme::ICON_LG))
            .child("Back to App");
        let rows = pages.into_iter().map(|(kind, id, label, icon, count)| {
            let selected = kind == active
                || (kind == SettingsSectionKind::Connectors
                    && active == SettingsSectionKind::McpServers);
            crate::theme::sidebar_row(id, selected, &rush)
                .on_click(cx.listener(move |this, _, _, cx| this.select_section(kind, cx)))
                .child(crate::theme::sidebar_icon(icon, &rush))
                .child(div().flex_1().min_w_0().truncate().child(label))
                .when(count > 0, |row| {
                    row.child(
                        div()
                            .flex_shrink_0()
                            .min_w(px(18.0))
                            .h(px(18.0))
                            .px_1()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(crate::theme::RADIUS_PILL)
                            .bg(rush.accent)
                            .text_color(rush.on_accent)
                            .type_size(TYPE_MICRO)
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(count.to_string()),
                    )
                })
                .into_any_element()
        });
        v_flex()
            .id("settings-nav")
            .w_full()
            .flex_1()
            .min_h_0()
            .px_2()
            .gap(px(2.0))
            .child(back)
            .child(
                div()
                    .px_2()
                    .pt_3()
                    .pb_1()
                    .type_size(TYPE_MICRO)
                    .text_color(rush.text_subtle)
                    .child("Settings"),
            )
            .children(rows)
            .into_any_element()
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.flush_pending_input_syncs(window, cx);
        self.sync_dialog(window, cx);

        let rush = *cx.rush_theme();
        let active_section = self.app_state.read(cx).active_settings_section;

        // The header row only drags the window (and clears the notch while the sidebar is
        // hidden); the settings pages are listed in the sidebar, see `render_sidebar_nav`.
        let header = crate::shell::window_drag(h_flex().id("settings-header"))
            .w_full()
            .h(crate::shell::WINDOW_HEADER_HEIGHT)
            .flex_shrink_0();

        let page_content = match active_section {
            SettingsSectionKind::Providers => providers::render_providers_section(self, &rush, cx),
            SettingsSectionKind::Connectors | SettingsSectionKind::McpServers => {
                connectors::render_connectors_section(self, &rush, cx)
            }
            SettingsSectionKind::Usage => self.usage.clone().into_any_element(),
            SettingsSectionKind::Server => server::render_server_section(self, &rush, cx),
            SettingsSectionKind::App => app::render_app_section(self, &rush, cx),
            SettingsSectionKind::Sandbox => sandbox::render_sandbox_section(self, &rush, cx),
            SettingsSectionKind::Background => {
                background::render_background_section(self, &rush, cx)
            }
        };

        #[cfg(feature = "visual-snapshot")]
        if self.snapshot_scroll_to_bottom {
            self.page_scroll.scroll_to_bottom();
        }

        let padding = crate::theme::page_content_padding(window);
        let scroller = div()
            .id("settings-page-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.page_scroll)
            .vertical_scrollbar(&self.page_scroll)
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(688.0))
                    .mx_auto()
                    .px(padding)
                    .pt_2()
                    .pb(padding)
                    .child(page_content)
                    .when(self.loading_data && self.config.is_none(), |this| {
                        this.child(
                            div()
                                .pt_4()
                                .type_size(TYPE_MICRO)
                                .text_color(rush.text_subtle)
                                .child("Syncing settings with server…"),
                        )
                    }),
            );
        let page = crate::shell::work_area(
            v_flex()
                .size_full()
                .child(header)
                .child(scroller)
                .into_any_element(),
            rush,
        );

        h_flex().size_full().relative().child(page)
    }
}
