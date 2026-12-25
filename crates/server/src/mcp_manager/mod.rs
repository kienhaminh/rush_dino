//! McpManager: connects to external MCP servers, discovers their tools, and registers them
//! into the agent ToolRegistry as callable tools.
//!
//! A server URL may speak any MCP revision (see [`client`]): stateless Streamable HTTP
//! (2026-07-28), Streamable HTTP with sessions (2025-03-26 to 2025-11-25), or the deprecated
//! HTTP+SSE transport (2024-11-05). Per server, a watcher:
//!   1. finds the transport, starting from the one that answered last time;
//!   2. lists the tools (every page) and publishes them as `{server}__{tool}`;
//!   3. waits for `notifications/tools/list_changed` on `subscriptions/listen`, the legacy
//!      GET stream or the HTTP+SSE stream, or for the server's `ttlMs` when it sends none,
//!      then lists again; a lost or failed server keeps its last tool set and is retried
//!      with backoff.
//!
//! A server with `oauth = true` is reached with the operator's sign-in ([`oauth`], kept in
//! `credentials.toml`); until they sign in it waits with status `sign_in_required`. A call
//! answered with a question (such as Gmail's approval of a send) puts it to the operator as a
//! card and calls again with the answer ([`elicitation`]).

mod auth;
mod client;
pub(crate) mod connectors;
mod elicitation;
mod legacy_sse;
pub(crate) mod oauth;
mod pins;
mod sse;
mod streamable;
mod tool_headers;
mod tools;

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, RwLock, Weak},
    time::{Duration, Instant},
};

use serde::Serialize;
use tracing::{error, info};

use rushdino_agent::{
    tool_registry::{ToolRegistry, ToolSource},
    SharedUserInputBroker,
};
use rushdino_common::McpServerConfig;

use auth::McpAuth;
pub(crate) use auth::{CredentialsSaved, SignInRequired};
use client::{connect, Era, McpClient, McpDiscoveredTool};
use tools::{mcp_tools, ToolEnv};

use crate::{
    config_store::ConfigStore, github::account::Accounts, pending_map::PendingExpiringMap,
};
use pins::ToolPins;

/// How long the operator has to finish a sign-in in the browser.
pub(crate) const SIGN_IN_TTL: Duration = Duration::from_secs(10 * 60);
const SIGN_IN_LIMIT: usize = 16;

/// Connection status for a single MCP server.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum McpConnectionStatus {
    Connecting,
    Connected,
    Error {
        message: String,
    },
    /// Waits for the operator to sign in (again).
    SignInRequired {
        message: String,
    },
}

/// Public snapshot of one server's state.
#[derive(Debug, Clone, Serialize)]
pub struct McpServerStatus {
    pub name: String,
    pub status: McpConnectionStatus,
    pub tool_count: usize,
    /// Seconds since the last successful contact with this server, if any.
    pub last_seen_secs: Option<u64>,
    /// The MCP revision the server answered with, once connected.
    pub protocol_version: Option<String>,
    pub url: String,
    /// Reached with the operator's OAuth sign-in.
    pub oauth: bool,
    /// Whether a sign-in is saved for it (OAuth servers only).
    pub signed_in: bool,
    /// Reached as the GitHub account signed in on the server's machine.
    pub github_account: bool,
    /// Whether it is reached with a fixed header, such as an API key. The value stays here.
    pub header: bool,
    pub scopes: Vec<String>,
    /// Tools that appeared or changed after its first listing and that the operator has not
    /// marked reviewed ([`pins`]).
    pub tools_changed: Vec<String>,
}

/// Runtime state for one configured MCP server.
struct McpServerState {
    config: McpServerConfig,
    /// Identity of the connection and its discovered capabilities.
    generation: Arc<()>,
    status: McpConnectionStatus,
    tools: Vec<McpDiscoveredTool>,
    last_seen_at: Option<Instant>,
    client: Option<McpClient>,
    /// The transport that answered last, so reconnects and one-off calls start there.
    era: Option<Era>,
    protocol_version: Option<String>,
    auth: McpAuth,
    /// See [`McpServerStatus::tools_changed`].
    tools_changed: Vec<String>,
}

/// Manages connections to all configured external MCP servers.
pub struct McpManager {
    state: Arc<RwLock<HashMap<String, McpServerState>>>,
    /// Lazily initialised on first reconcile call so that creating a McpManager
    /// at startup is free when no MCP servers are configured.
    http: std::sync::OnceLock<reqwest::Client>,
    /// Registry of the current engine; watchers publish discovered tools here.
    registry: Arc<RwLock<Weak<ToolRegistry>>>,
    watchers: Mutex<HashMap<String, tokio::task::JoinHandle<()>>>,
    /// Where OAuth sign-ins are kept; without it OAuth servers cannot be reached.
    store: Option<Arc<ConfigStore>>,
    credentials_saved: Option<CredentialsSaved>,
    sign_ins: PendingExpiringMap<oauth::PendingSignIn>,
    /// Where a server's questions go; without it they are refused.
    operator: Option<SharedUserInputBroker>,
    /// What each server's tools looked like when last listed; without it nothing is pinned.
    pins: Option<ToolPins>,
    /// The GitHub account GitHub-account connectors are reached as.
    github: std::sync::OnceLock<Arc<Accounts>>,
}

impl McpManager {
    /// Create a new manager with an empty server list.
    ///
    /// This is intentionally cheap — no network client is allocated until
    /// [`reconcile`](Self::reconcile) is first called.
    pub fn new(
        store: Option<Arc<ConfigStore>>,
        credentials_saved: Option<CredentialsSaved>,
        operator: Option<SharedUserInputBroker>,
        pool: Option<Arc<sqlx::SqlitePool>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            state: Arc::new(RwLock::new(HashMap::new())),
            http: std::sync::OnceLock::new(),
            registry: Arc::new(RwLock::new(Weak::new())),
            watchers: Mutex::new(HashMap::new()),
            store,
            credentials_saved,
            sign_ins: PendingExpiringMap::new(SIGN_IN_TTL, SIGN_IN_LIMIT),
            operator,
            pins: pool.map(ToolPins::new),
            github: std::sync::OnceLock::new(),
        })
    }

    /// The operator has looked at the changed tools of connector `name`.
    pub(crate) async fn mark_tools_reviewed(&self, name: &str) -> rushdino_common::Result<()> {
        if let Some(pins) = &self.pins {
            pins.mark_reviewed(name).await?;
        }
        if let Some(entry) = self
            .state
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(name)
        {
            entry.tools_changed.clear();
        }
        Ok(())
    }

    /// Forgets the pins of a removed connector.
    pub(crate) async fn forget_pins(&self, name: &str) {
        if let Some(pins) = &self.pins {
            if let Err(error) = pins.forget(name).await {
                tracing::warn!(%error, server = name, "could not forget the connector's tool pins");
            }
        }
    }

    /// What the tools of every server share.
    fn tool_env(&self) -> ToolEnv {
        ToolEnv {
            http: self.http_client().clone(),
            state: Arc::clone(&self.state),
            operator: self.operator.clone(),
        }
    }

    /// The tool bots know as `full_name`, for a page of My Space to call.
    pub(crate) fn tool(&self, full_name: &str) -> Option<tools::McpTool> {
        tools::tool_named(full_name, &self.tool_env())
    }

    pub(crate) fn http(&self) -> &reqwest::Client {
        self.http_client()
    }

    /// Sign-ins waiting for the browser, by sign-in id.
    pub(crate) fn sign_ins(&self) -> &PendingExpiringMap<oauth::PendingSignIn> {
        &self.sign_ins
    }

    fn auth_for(&self, config: &McpServerConfig) -> McpAuth {
        McpAuth::for_server(
            config,
            self.store.as_ref(),
            self.http_client(),
            self.credentials_saved.clone(),
            self.github.get(),
        )
    }

    /// Reaches GitHub-account connectors with the account `accounts` reads.
    pub(crate) fn use_github_accounts(&self, accounts: Arc<Accounts>) {
        let _ = self.github.set(accounts);
    }

    /// Connects again every connector that uses the machine's GitHub account, such as after
    /// it signed in.
    pub(crate) fn restart_github_account_servers(&self) {
        let names: Vec<String> = self
            .state
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .filter(|entry| entry.config.github_account)
            .map(|entry| entry.config.name.clone())
            .collect();
        for name in names {
            self.restart(&name);
        }
    }

    /// Connects to `name` again from scratch, such as after the operator signed in.
    pub(crate) fn restart(&self, name: &str) {
        let config = {
            let mut map = self.state.write().unwrap_or_else(|e| e.into_inner());
            let Some(entry) = map.get_mut(name) else {
                return;
            };
            entry.status = McpConnectionStatus::Connecting;
            entry.generation = Arc::new(());
            entry.client = None;
            entry.era = None;
            entry.auth = self.auth_for(&entry.config);
            entry.config.clone()
        };
        let mut watchers = self.watchers.lock().unwrap_or_else(|e| e.into_inner());
        self.spawn_watcher(&mut watchers, &config);
    }

    /// Forgets the tools of `name` until it connects again, such as after a sign-out.
    pub(crate) fn sign_out(&self, name: &str, message: String) {
        if let Some(watcher) = self
            .watchers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(name)
        {
            watcher.abort();
        }
        if let Some(entry) = self
            .state
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(name)
        {
            entry.status = McpConnectionStatus::SignInRequired { message };
            entry.generation = Arc::new(());
            entry.tools.clear();
            entry.client = None;
            entry.era = None;
            entry.protocol_version = None;
        }
        if let Some(registry) = self.current_registry() {
            registry.replace_source(ToolSource::Mcp(name.to_owned()), Vec::new());
        }
    }

    fn spawn_watcher(
        &self,
        watchers: &mut HashMap<String, tokio::task::JoinHandle<()>>,
        cfg: &McpServerConfig,
    ) {
        let watcher = tokio::spawn(watch_server(
            cfg.clone(),
            self.tool_env(),
            self.registry.clone(),
            self.pins.clone(),
        ));
        if let Some(previous) = watchers.insert(cfg.name.clone(), watcher) {
            previous.abort();
        }
    }

    fn http_client(&self) -> &reqwest::Client {
        self.http.get_or_init(|| {
            reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(15))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new())
        })
    }

    /// Replace the server list and (re)connect to every configured server.
    /// Servers that were removed are dropped.
    pub fn reconcile(&self, servers: &[McpServerConfig]) {
        self.reconcile_inner(servers, None);
    }

    /// Like `reconcile`, and publishes discovered tools into `registry`.
    pub fn reconcile_and_register(&self, servers: &[McpServerConfig], registry: Arc<ToolRegistry>) {
        self.reconcile_inner(servers, Some(registry));
    }

    fn reconcile_inner(&self, servers: &[McpServerConfig], registry: Option<Arc<ToolRegistry>>) {
        if let Some(registry) = &registry {
            *self.registry.write().unwrap_or_else(|e| e.into_inner()) = Arc::downgrade(registry);
        }
        let new_names: std::collections::HashSet<String> =
            servers.iter().map(|s| s.name.clone()).collect();

        let mut watchers = self.watchers.lock().unwrap_or_else(|e| e.into_inner());
        watchers.retain(|name, watcher| {
            let keep = new_names.contains(name);
            if !keep {
                watcher.abort();
            }
            keep
        });
        {
            let mut map = self.state.write().unwrap_or_else(|e| e.into_inner());
            map.retain(|k, _| new_names.contains(k));
        }
        if let Some(registry) = self.current_registry() {
            let names: Vec<&str> = new_names.iter().map(String::as_str).collect();
            registry.retain_mcp_sources(&names);
        }

        for cfg in servers {
            let needs_spawn = {
                let mut map = self.state.write().unwrap_or_else(|e| e.into_inner());
                match map.get_mut(&cfg.name) {
                    Some(entry) if entry.config.same_connection(cfg) => {
                        entry.config = cfg.clone();
                        if let Some(reg) = &registry {
                            if !entry.tools.is_empty() {
                                reg.replace_source(
                                    ToolSource::Mcp(cfg.name.clone()),
                                    mcp_tools(&cfg.name, &entry.tools, &self.tool_env()),
                                );
                            }
                        }
                        watchers
                            .get(&cfg.name)
                            .is_none_or(tokio::task::JoinHandle::is_finished)
                    }
                    Some(entry) => {
                        entry.status = McpConnectionStatus::Connecting;
                        entry.generation = Arc::new(());
                        entry.config = cfg.clone();
                        entry.client = None;
                        entry.era = None;
                        entry.protocol_version = None;
                        entry.auth = self.auth_for(cfg);
                        true
                    }
                    None => {
                        map.insert(
                            cfg.name.clone(),
                            McpServerState {
                                config: cfg.clone(),
                                generation: Arc::new(()),
                                status: McpConnectionStatus::Connecting,
                                tools: vec![],
                                last_seen_at: None,
                                client: None,
                                era: None,
                                protocol_version: None,
                                auth: self.auth_for(cfg),
                                tools_changed: Vec::new(),
                            },
                        );
                        true
                    }
                }
            };
            if needs_spawn {
                self.spawn_watcher(&mut watchers, cfg);
            }
        }
    }

    fn current_registry(&self) -> Option<Arc<ToolRegistry>> {
        self.registry
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .upgrade()
    }

    /// Publishes every discovered tool into `registry` and keeps it as the
    /// target for later discoveries. Each tool is named `{server_name}__{tool_name}`.
    pub fn register_into(&self, registry: &Arc<ToolRegistry>) {
        *self.registry.write().unwrap_or_else(|e| e.into_inner()) = Arc::downgrade(registry);
        let env = self.tool_env();
        let map = self.state.read().unwrap_or_else(|e| e.into_inner());
        for (server_name, server) in map.iter() {
            registry.replace_source(
                ToolSource::Mcp(server_name.clone()),
                mcp_tools(server_name, &server.tools, &env),
            );
        }
    }

    /// Return a snapshot of all server statuses, sorted by name for stable UI ordering.
    pub fn status_snapshot(&self) -> Vec<McpServerStatus> {
        let grants = self
            .store
            .as_ref()
            .and_then(|store| store.load_credentials_cached().ok());
        let map = self.state.read().unwrap_or_else(|e| e.into_inner());
        let mut result: Vec<McpServerStatus> = map
            .values()
            .map(|s| McpServerStatus {
                name: s.config.name.clone(),
                status: s.status.clone(),
                tool_count: s.tools.len(),
                last_seen_secs: s.last_seen_at.map(|t| t.elapsed().as_secs()),
                protocol_version: s.protocol_version.clone(),
                url: s.config.url.clone(),
                oauth: s.config.oauth,
                github_account: s.config.github_account,
                signed_in: s.config.oauth
                    && grants.as_ref().is_some_and(|credentials| {
                        credentials
                            .mcp_oauth
                            .get(&s.config.name)
                            .is_some_and(|grant| grant.url == s.config.url)
                    }),
                header: s.config.auth_header.is_some(),
                scopes: s.config.scopes.clone(),
                tools_changed: s.tools_changed.clone(),
            })
            .collect();
        result.sort_by(|a, b| a.name.cmp(&b.name));
        result
    }

    /// Stops all MCP server watchers and drops active sessions on server shutdown.
    pub async fn shutdown(&self) {
        let handles: Vec<tokio::task::JoinHandle<()>> = self
            .watchers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain()
            .map(|(_, handle)| handle)
            .collect();
        for handle in &handles {
            handle.abort();
        }
        for handle in handles {
            let _ = handle.await;
        }
        self.state
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }
}

impl Drop for McpManager {
    fn drop(&mut self) {
        if let Ok(watchers) = self.watchers.lock() {
            for watcher in watchers.values() {
                watcher.abort();
            }
        }
    }
}

const MIN_RETRY: Duration = Duration::from_secs(1);
const MAX_RETRY: Duration = Duration::from_secs(30);

/// Keeps one server's tool set current: discovers, then waits for a change and
/// rediscovers. A lost or failed server keeps its last tool set and is retried with backoff.
async fn watch_server(
    cfg: McpServerConfig,
    env: ToolEnv,
    registry: Arc<RwLock<Weak<ToolRegistry>>>,
    pins: Option<ToolPins>,
) {
    let (http, state) = (env.http.clone(), Arc::clone(&env.state));
    let name = cfg.name.clone();
    let mut retry = MIN_RETRY;
    let mut hint: Option<Era> = None;
    loop {
        info!(server = %name, "mcp: discovering tools");
        let Some((auth, generation)) = state
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&name)
            .map(|entry| (entry.auth.clone(), Arc::clone(&entry.generation)))
        else {
            return;
        };
        let outcome = match connect(&http, &cfg, &auth, hint).await {
            Ok(mut connected) => {
                retry = MIN_RETRY;
                hint = Some(connected.era);
                let protocol_version = connected.client.protocol_version();
                info!(
                    server = %name,
                    tools = connected.tools.len(),
                    protocol = %protocol_version,
                    "mcp: tools discovered"
                );
                let tools_changed = match &pins {
                    Some(pins) => match pins.check(&name, &connected.tools).await {
                        Ok(changed) => Some(changed),
                        Err(err) => {
                            error!(server = %name, error = %err, "mcp: could not pin the tools");
                            None
                        }
                    },
                    None => None,
                };
                {
                    let mut state = state.write().unwrap_or_else(|e| e.into_inner());
                    let Some(entry) = state.get_mut(&name) else {
                        return;
                    };
                    if !Arc::ptr_eq(&entry.generation, &generation)
                        || !entry.config.same_connection(&cfg)
                    {
                        return;
                    }
                    entry.status = McpConnectionStatus::Connected;
                    if entry.tools != connected.tools {
                        entry.generation = Arc::new(());
                    }
                    entry.tools = connected.tools.clone();
                    entry.last_seen_at = Some(Instant::now());
                    entry.client = Some(connected.client.clone());
                    entry.era = Some(connected.era);
                    entry.protocol_version = Some(protocol_version);
                    if let Some(changed) = tools_changed {
                        entry.tools_changed = changed;
                    }
                }
                let _client_guard = ClientGuard {
                    state: Arc::clone(&state),
                    name: name.clone(),
                    client: connected.client.clone(),
                };
                if let Some(reg) = registry.read().unwrap_or_else(|e| e.into_inner()).upgrade() {
                    reg.replace_source(
                        ToolSource::Mcp(name.clone()),
                        mcp_tools(&name, &connected.tools, &env),
                    );
                }
                connected.watch.changed().await
            }
            Err(err) => Err(err),
        };
        match outcome {
            Ok(()) => continue,
            Err(err) if err.downcast_ref::<SignInRequired>().is_some() => {
                // Only the operator can fix this; signing in restarts the watcher.
                info!(server = %name, reason = %err, "mcp: waiting for the operator to sign in");
                if let Some(entry) = state
                    .write()
                    .unwrap_or_else(|e| e.into_inner())
                    .get_mut(&name)
                {
                    entry.status = McpConnectionStatus::SignInRequired {
                        message: err.to_string(),
                    };
                }
                return;
            }
            Err(err) => {
                error!(server = %name, error = %err, "mcp: server unavailable");
                hint = None;
                if let Some(entry) = state
                    .write()
                    .unwrap_or_else(|e| e.into_inner())
                    .get_mut(&name)
                {
                    entry.status = McpConnectionStatus::Error {
                        message: err.to_string(),
                    };
                }
                tokio::time::sleep(retry).await;
                retry = (retry * 2).min(MAX_RETRY);
            }
        }
    }
}

/// Takes a connection out of the server's state when its watcher moves on, and fails the
/// calls still waiting on it.
struct ClientGuard {
    state: Arc<RwLock<HashMap<String, McpServerState>>>,
    name: String,
    client: McpClient,
}

impl Drop for ClientGuard {
    fn drop(&mut self) {
        if let Ok(mut map) = self.state.write() {
            if let Some(entry) = map.get_mut(&self.name) {
                if entry
                    .client
                    .as_ref()
                    .is_some_and(|current| current.same_as(&self.client))
                {
                    entry.client = None;
                }
            }
        }
        self.client.close();
    }
}
