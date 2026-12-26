//! Connecting from the connect dialog. The dialog stays open until the server it connects to has
//! answered and accepted this desktop's key; only then does the app switch to it. While it tries,
//! the server in use keeps running, so a failure leaves the app where it was and the reason on
//! the server's row. Starting the app and the Settings › Server and Move data flows connect
//! through [`AppState::boot`] and [`AppState::select_server_profile`] as before.

use std::sync::Arc;

use gpui::Context;

use super::{ActiveServerInfo, AppState, ServerStatus, connect_remote_profile, profile_credential};
use crate::client::profiles::save_saved_servers;
use crate::client::{ApiClient, BackendProcess, Credential, ServerKind};
use crate::models::HealthResponse;

/// What the connect dialog is waiting on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PendingConnect {
    /// A saved remote server, by profile id: the app switches to it once it answers.
    Server(String),
    /// The selected server, starting again (Reconnect, or this computer's server off macOS): the
    /// dialog closes once it is ready.
    Current,
}

impl AppState {
    /// The dialog's Connect on a saved server. A remote server is reached first and switched to
    /// after; this computer's server goes through its own check (`use_local_server`).
    pub fn connect_saved_server(&mut self, profile_id: String, cx: &mut Context<Self>) {
        let Some(profile) = self
            .saved_servers
            .profiles
            .iter()
            .find(|p| p.id == profile_id)
            .cloned()
        else {
            return;
        };
        if profile.kind == ServerKind::Local {
            self.drop_pending_connect();
            #[cfg(not(target_os = "macos"))]
            {
                self.pending_connect = Some(PendingConnect::Current);
            }
            self.select_server_profile(profile_id, cx);
            #[cfg(not(target_os = "macos"))]
            if !matches!(self.server_status, ServerStatus::Starting) {
                self.pending_connect = None;
            }
            return;
        }
        self.connect_remote_first(profile_id, None, cx);
    }

    /// Reaches a saved remote server while the current one keeps running.
    pub(super) fn connect_remote_first(
        &mut self,
        profile_id: String,
        known: Option<(String, Credential)>,
        cx: &mut Context<Self>,
    ) {
        let Some(profile) = self
            .saved_servers
            .profiles
            .iter()
            .find(|p| p.id == profile_id)
            .cloned()
        else {
            return;
        };
        self.connect_attempt = self.connect_attempt.wrapping_add(1);
        let attempt = self.connect_attempt;
        self.connect_error = None;
        let target = profile
            .api_url
            .clone()
            .ok_or_else(|| "This server has no address. Pair it again.".to_owned())
            .and_then(|url| {
                profile_credential(&profile.id, known, self.secret_store.as_ref())
                    .map(|credential| (url, credential))
            });
        let (base_url, credential) = match target {
            Ok(target) => target,
            Err(message) => {
                self.pending_connect = None;
                self.connect_error = Some((profile_id, message));
                cx.notify();
                return;
            }
        };
        self.pending_connect = Some(PendingConnect::Server(profile_id.clone()));
        let secret_store = Arc::clone(&self.secret_store);
        let id = profile_id.clone();
        self.spawn_tokio(
            cx,
            async move {
                let (process, health) =
                    connect_remote_profile(&base_url, credential, Some(id), secret_store).await?;
                let api = Arc::new(ApiClient::with_credential(
                    process.base_url.clone(),
                    process.credential.clone(),
                ));
                Ok::<_, anyhow::Error>((process, api, health))
            },
            move |state, result, cx| {
                let current = state.connect_attempt == attempt
                    && state.pending_connect.as_ref()
                        == Some(&PendingConnect::Server(profile_id.clone()));
                if !current {
                    // Cancelled, or another server was picked since.
                    state.runtime.spawn_blocking(move || drop(result));
                    return;
                }
                state.pending_connect = None;
                match result {
                    Ok((process, api, health)) => {
                        state.switch_to_remote(profile_id, process, api, health, cx);
                    }
                    Err(err) => state.connect_error = Some((profile_id, err.to_string())),
                }
            },
        );
        cx.notify();
    }

    /// The new server answered: drop the old one, select the new one and load it.
    fn switch_to_remote(
        &mut self,
        profile_id: String,
        process: BackendProcess,
        api: Arc<ApiClient>,
        health: HealthResponse,
        cx: &mut Context<Self>,
    ) {
        let Some(profile) = self
            .saved_servers
            .profiles
            .iter()
            .find(|p| p.id == profile_id)
            .cloned()
        else {
            self.runtime.spawn_blocking(move || drop(process));
            return;
        };
        let previous = self.server_identity();
        self.reset_server_session_state(cx);
        self.env_server_released = true;
        self.saved_servers.active_profile_id = Some(profile.id.clone());
        let saved = save_saved_servers(&self.saved_servers);
        self.active_server = Some(ActiveServerInfo {
            profile_id: Some(profile.id),
            name: profile.name,
            kind: ServerKind::Remote,
            api_url: profile.api_url,
            from_env: false,
        });
        self.show_server_connect = false;
        self.prepare_server_drafts(previous, cx);
        self.hydrate_from_app_cache(cx);
        self.activate_server(process, api, health, cx);
        if let Err(err) = saved {
            self.last_error = Some(format!("Failed to save server profile: {err}"));
        }
    }

    /// The recovery view's Reconnect: the dialog stays open, with the button busy, until the
    /// server is back or fails again.
    pub fn reconnect_from_dialog(&mut self, cx: &mut Context<Self>) {
        self.pending_connect = Some(PendingConnect::Current);
        self.connect_error = None;
        self.retry_connect(cx);
        if !matches!(self.server_status, ServerStatus::Starting) {
            // It failed before reaching the server (no saved key): the dialog shows why.
            self.pending_connect = None;
        }
    }

    /// The dialog's connect, if any, is no longer wanted: a server still being reached is never
    /// switched to, and the server in use stays.
    pub(crate) fn drop_pending_connect(&mut self) {
        self.pending_connect = None;
        self.connect_error = None;
    }

    /// Called once a server is ready: the dialog waiting on it closes.
    pub(super) fn finish_pending_connect(&mut self) {
        if self.pending_connect == Some(PendingConnect::Current) {
            self.pending_connect = None;
            self.show_server_connect = false;
        }
    }

    /// Called when the selected server fails to start: the dialog shows why and stops waiting.
    pub(super) fn fail_pending_connect(&mut self) {
        if self.pending_connect == Some(PendingConnect::Current) {
            self.pending_connect = None;
        }
    }

    /// Whether the dialog is connecting to `profile_id`.
    pub(crate) fn connecting_to(&self, profile_id: &str) -> bool {
        matches!(&self.pending_connect, Some(PendingConnect::Server(id)) if id == profile_id)
    }

    /// Whether the dialog waits for the selected server to start again.
    pub(crate) fn reconnecting(&self) -> bool {
        self.pending_connect == Some(PendingConnect::Current)
            && matches!(self.server_status, ServerStatus::Starting)
    }

    /// Screenshot fixture: the dialog connecting to `server` (or reconnecting the selected one),
    /// or showing why `failed` did not connect.
    #[cfg(feature = "visual-snapshot")]
    pub fn fixture_connect(
        &mut self,
        server: Option<&str>,
        reconnecting: bool,
        failed: Option<(&str, &str)>,
    ) {
        self.pending_connect = if reconnecting {
            Some(PendingConnect::Current)
        } else {
            server.map(|id| PendingConnect::Server(id.to_owned()))
        };
        self.connect_error = failed.map(|(id, reason)| (id.to_owned(), reason.to_owned()));
    }
}
