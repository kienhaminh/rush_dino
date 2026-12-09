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

mod client;
mod legacy_sse;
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

use rushdino_agent::tool_registry::{ToolRegistry, ToolSource};
use rushdino_common::McpServerConfig;

use client::{connect, Era, McpClient, McpDiscoveredTool};
use tools::mcp_tools;

/// Connection status for a single MCP server.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum McpConnectionStatus {
    Connecting,
    Connected,
    Error { message: String },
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
}

/// Runtime state for one configured MCP server.
struct McpServerState {
    config: McpServerConfig,
    status: McpConnectionStatus,
    tools: Vec<McpDiscoveredTool>,
    last_seen_at: Option<Instant>,
    client: Option<McpClient>,
    /// The transport that answered last, so reconnects and one-off calls start there.
    era: Option<Era>,
    protocol_version: Option<String>,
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
}

impl McpManager {
    /// Create a new manager with an empty server list.
    ///
    /// This is intentionally cheap — no network client is allocated until
    /// [`reconcile`](Self::reconcile) is first called.
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Arc::new(RwLock::new(HashMap::new())),
            http: std::sync::OnceLock::new(),
            registry: Arc::new(RwLock::new(Weak::new())),
            watchers: Mutex::new(HashMap::new()),
        })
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
                    Some(entry) if entry.config == *cfg => {
                        if let Some(reg) = &registry {
                            if !entry.tools.is_empty() {
                                reg.replace_source(
                                    ToolSource::Mcp(cfg.name.clone()),
                                    mcp_tools(
                                        &cfg.name,
                                        &entry.tools,
                                        self.http_client(),
                                        &self.state,
                                    ),
                                );
                            }
                        }
                        watchers
                            .get(&cfg.name)
                            .is_none_or(tokio::task::JoinHandle::is_finished)
                    }
                    Some(entry) => {
                        entry.status = McpConnectionStatus::Connecting;
                        entry.config = cfg.clone();
                        entry.client = None;
                        entry.era = None;
                        entry.protocol_version = None;
                        true
                    }
                    None => {
                        map.insert(
                            cfg.name.clone(),
                            McpServerState {
                                config: cfg.clone(),
                                status: McpConnectionStatus::Connecting,
                                tools: vec![],
                                last_seen_at: None,
                                client: None,
                                era: None,
                                protocol_version: None,
                            },
                        );
                        true
                    }
                }
            };
            if needs_spawn {
                let watcher = tokio::spawn(watch_server(
                    cfg.clone(),
                    self.http_client().clone(),
                    self.state.clone(),
                    self.registry.clone(),
                ));
                if let Some(previous) = watchers.insert(cfg.name.clone(), watcher) {
                    previous.abort();
                }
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
        let map = self.state.read().unwrap_or_else(|e| e.into_inner());
        for (server_name, server) in map.iter() {
            registry.replace_source(
                ToolSource::Mcp(server_name.clone()),
                mcp_tools(server_name, &server.tools, self.http_client(), &self.state),
            );
        }
    }

    /// Return a snapshot of all server statuses, sorted by name for stable UI ordering.
    pub fn status_snapshot(&self) -> Vec<McpServerStatus> {
        let map = self.state.read().unwrap_or_else(|e| e.into_inner());
        let mut result: Vec<McpServerStatus> = map
            .values()
            .map(|s| McpServerStatus {
                name: s.config.name.clone(),
                status: s.status.clone(),
                tool_count: s.tools.len(),
                last_seen_secs: s.last_seen_at.map(|t| t.elapsed().as_secs()),
                protocol_version: s.protocol_version.clone(),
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
    http: reqwest::Client,
    state: Arc<RwLock<HashMap<String, McpServerState>>>,
    registry: Arc<RwLock<Weak<ToolRegistry>>>,
) {
    let name = cfg.name.clone();
    let mut retry = MIN_RETRY;
    let mut hint: Option<Era> = None;
    loop {
        info!(server = %name, "mcp: discovering tools");
        let outcome = match connect(&http, &cfg, hint).await {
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
                if let Some(entry) = state
                    .write()
                    .unwrap_or_else(|e| e.into_inner())
                    .get_mut(&name)
                {
                    entry.status = McpConnectionStatus::Connected;
                    entry.tools = connected.tools.clone();
                    entry.last_seen_at = Some(Instant::now());
                    entry.client = Some(connected.client.clone());
                    entry.era = Some(connected.era);
                    entry.protocol_version = Some(protocol_version);
                }
                let _client_guard = ClientGuard {
                    state: Arc::clone(&state),
                    name: name.clone(),
                    client: connected.client.clone(),
                };
                if let Some(reg) = registry.read().unwrap_or_else(|e| e.into_inner()).upgrade() {
                    reg.replace_source(
                        ToolSource::Mcp(name.clone()),
                        mcp_tools(&name, &connected.tools, &http, &state),
                    );
                }
                connected.watch.changed().await
            }
            Err(err) => Err(err),
        };
        match outcome {
            Ok(()) => continue,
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
