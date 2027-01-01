//! Moving data between servers, as the app sees it: which servers a move can use, how it reaches
//! each one, and what the app does once a move finished. The move itself is
//! [`crate::client::state_transfer`].
use std::sync::Arc;

use gpui::Context;

use super::AppState;
use crate::client::keychain::SECRET_STORE_LABEL;
#[cfg(not(target_os = "macos"))]
use crate::client::profiles::is_loopback_url;
use crate::client::{ApiClient, BackendProcess, Credential, ServerKind};

/// A server data can move from or to: a saved server, or this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferServer {
    /// The saved profile's id, or `local` for this computer when it has no profile.
    pub key: String,
    pub name: String,
    pub kind: ServerKind,
    pub profile_id: Option<String>,
}

/// How a move reaches a server.
#[derive(Debug)]
pub enum TransferEndpoint {
    /// The connection the app uses now.
    Connected(Arc<ApiClient>),
    /// A saved server elsewhere, signed with this desktop's credential for it.
    Remote {
        base_url: String,
        credential: Credential,
    },
    /// This computer's server, run by a developer setup (`RUSHDINO_URL`).
    External {
        base_url: String,
        secret_hex: String,
    },
    /// This computer's server, started for the move and stopped after it.
    #[cfg(not(target_os = "macos"))]
    StartLocal,
    /// Connect to an already running local server on macOS.
    #[cfg(target_os = "macos")]
    ExistingLocal(String, String),
}

/// A server opened for a move, with the local server started for it, if any.
pub struct OpenedServer {
    pub api: Arc<ApiClient>,
    started: Option<BackendProcess>,
}

impl TransferEndpoint {
    pub async fn open(self) -> Result<OpenedServer, String> {
        match self {
            Self::Connected(api) => Ok(OpenedServer { api, started: None }),
            Self::Remote {
                base_url,
                credential,
            } => {
                let (process, _) = BackendProcess::connect_remote(&base_url, credential)
                    .await
                    .map_err(|err| err.to_string())?;
                Ok(OpenedServer {
                    api: Arc::new(ApiClient::with_credential(
                        process.base_url.clone(),
                        process.credential.clone(),
                    )),
                    started: None,
                })
            }
            Self::External {
                base_url,
                secret_hex,
            } => Ok(OpenedServer {
                api: Arc::new(ApiClient::new(base_url, &secret_hex).map_err(|e| e.message)?),
                started: None,
            }),
            #[cfg(target_os = "macos")]
            Self::ExistingLocal(expected, home_id) => {
                let (process, _) = BackendProcess::connect_existing_local(&expected, &home_id)
                    .await
                    .map_err(|err| format!("Could not connect to this computer’s server: {err}"))?;
                Ok(OpenedServer {
                    api: Arc::new(ApiClient::with_credential(
                        process.base_url.clone(),
                        process.credential.clone(),
                    )),
                    started: None,
                })
            }
            #[cfg(not(target_os = "macos"))]
            Self::StartLocal => {
                let (process, _) = BackendProcess::start()
                    .await
                    .map_err(|err| format!("Could not start this computer's server: {err}"))?;
                Ok(OpenedServer {
                    api: Arc::new(ApiClient::with_credential(
                        process.base_url.clone(),
                        process.credential.clone(),
                    )),
                    started: Some(process),
                })
            }
        }
    }
}

impl OpenedServer {
    /// Stops the local server started for the move, if any.
    pub async fn close(self) {
        if let Some(mut process) = self.started {
            let _ = tokio::task::spawn_blocking(move || process.stop()).await;
        }
    }
}

impl AppState {
    /// The servers data can move between: the saved ones, and this computer when it can run
    /// RushDino but has no saved profile yet.
    pub fn transfer_servers(&self) -> Vec<TransferServer> {
        let mut servers: Vec<TransferServer> = self
            .saved_servers
            .profiles
            .iter()
            .filter(|profile| match profile.kind {
                ServerKind::Remote => profile.api_url.is_some(),
                ServerKind::Local => {
                    #[cfg(target_os = "macos")]
                    {
                        profile.api_url.is_some() && self.saved_servers.local_home_id.is_some()
                    }
                    #[cfg(not(target_os = "macos"))]
                    {
                        true
                    }
                }
            })
            .map(|profile| TransferServer {
                key: profile.id.clone(),
                name: profile.name.clone(),
                kind: profile.kind,
                profile_id: Some(profile.id.clone()),
            })
            .collect();
        #[cfg(target_os = "macos")]
        let local_runs = self
            .active_server
            .as_ref()
            .is_some_and(|server| server.kind == ServerKind::Local);
        #[cfg(not(target_os = "macos"))]
        let local_runs = self.local_binary_available
            || self
                .active_server
                .as_ref()
                .is_some_and(|server| server.kind == ServerKind::Local)
            || BackendProcess::env_override().is_some_and(|(url, _)| is_loopback_url(&url));
        if local_runs && !servers.iter().any(|s| s.kind == ServerKind::Local) {
            servers.insert(
                0,
                TransferServer {
                    key: "local".to_owned(),
                    name: "This computer".to_owned(),
                    kind: ServerKind::Local,
                    profile_id: None,
                },
            );
        }
        servers
    }

    /// Whether the app uses `server` now.
    pub fn is_connected_to(&self, server: &TransferServer) -> bool {
        let Some(active) = self.active_server.as_ref() else {
            return false;
        };
        match server.kind {
            ServerKind::Local => active.kind == ServerKind::Local,
            ServerKind::Remote => {
                !active.from_env
                    && server.profile_id.is_some()
                    && active.profile_id == server.profile_id
            }
        }
    }

    /// How a move reaches `server`. Reads the saved credential of a server the app does not use
    /// now.
    pub fn transfer_endpoint(&self, server: &TransferServer) -> Result<TransferEndpoint, String> {
        if self.is_connected_to(server)
            && let Some(api) = self.api.clone()
        {
            return Ok(TransferEndpoint::Connected(api));
        }
        match server.kind {
            ServerKind::Local => {
                #[cfg(target_os = "macos")]
                {
                    let expected = server
                        .profile_id
                        .as_deref()
                        .and_then(|id| self.saved_servers.profiles.iter().find(|p| p.id == id))
                        .and_then(|p| p.api_url.clone())
                        .ok_or_else(|| {
                            "Connect to this computer’s running server first.".to_owned()
                        })?;
                    let home_id = self.saved_servers.local_home_id.clone().ok_or_else(|| {
                        "Connect to this computer’s running server first.".to_owned()
                    })?;
                    Ok(TransferEndpoint::ExistingLocal(expected, home_id))
                }
                #[cfg(not(target_os = "macos"))]
                if let Some((base_url, secret_hex)) =
                    BackendProcess::env_override().filter(|(url, _)| is_loopback_url(url))
                {
                    Ok(TransferEndpoint::External {
                        base_url,
                        secret_hex,
                    })
                } else if self.local_binary_available {
                    Ok(TransferEndpoint::StartLocal)
                } else {
                    Err("RushDino's server isn't installed on this computer.".to_owned())
                }
            }
            ServerKind::Remote => {
                let profile = server
                    .profile_id
                    .as_deref()
                    .and_then(|id| self.saved_servers.profiles.iter().find(|p| p.id == id))
                    .ok_or_else(|| format!("{} is no longer saved.", server.name))?;
                let base_url = profile
                    .api_url
                    .clone()
                    .ok_or_else(|| format!("{} has no address. Pair it again.", server.name))?;
                let stored = self
                    .secret_store
                    .load_secret(&profile.id)
                    .map_err(|err| {
                        format!("Could not read the credential from {SECRET_STORE_LABEL}: {err}")
                    })?
                    .ok_or_else(|| {
                        format!(
                            "The credential for {} is missing from {SECRET_STORE_LABEL}. Pair \
                             it again.",
                            server.name
                        )
                    })?;
                let credential = Credential::from_stored(&stored)?;
                Ok(TransferEndpoint::Remote {
                    base_url,
                    credential,
                })
            }
        }
    }

    /// After a move: a hand-over away from the server in use switches to the target; a move onto
    /// the server in use reloads everything, since all of its data changed.
    pub fn finish_move(
        &mut self,
        source: &TransferServer,
        target: &TransferServer,
        handed_over: bool,
        cx: &mut Context<Self>,
    ) {
        if handed_over && self.is_connected_to(source) {
            match target.profile_id.clone() {
                Some(id) => self.select_server_profile(id, cx),
                None => self.use_local_server(cx),
            }
        } else if self.is_connected_to(target) {
            self.retry_connect(cx);
        } else {
            self.refresh_hand_over(cx);
        }
    }

    /// Whether this server's outside work is stopped for a move (`GET /api/state`).
    pub fn refresh_hand_over(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let generation = self.connection_generation;
        self.spawn_tokio(
            cx,
            async move { api.transfer_status().await },
            move |state, result, _| {
                if state.connection_generation == generation {
                    // A server from before moves has no status: nothing is handed over there.
                    state.hand_over = result.ok().and_then(|status| status.hand_over);
                }
            },
        );
    }

    /// Runs the work a hand-over stopped here again.
    pub fn resume_hand_over(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        if self.resuming_hand_over {
            return;
        }
        self.resuming_hand_over = true;
        cx.notify();
        self.spawn_tokio(
            cx,
            async move { api.resume_hand_over().await },
            |state, result, cx| {
                state.resuming_hand_over = false;
                match result {
                    Ok(()) => {
                        state.hand_over = None;
                        state.refresh_telegram(cx);
                    }
                    Err(err) => {
                        state.last_error = Some(format!("Could not resume here: {}", err.message));
                    }
                }
            },
        );
    }
}
