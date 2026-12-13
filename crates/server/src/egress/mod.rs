//! The network proxy bots' shell commands and background processes go through (sandbox plan
//! GĐ0, enforcing since GĐ2). It records where they connect, in `egress_hosts` and the security
//! log, and refuses hosts made for receiving data, private and cloud metadata addresses, and
//! hosts that are neither on the known list nor granted to the bot (`sandbox_grants`); a refused
//! host reaches the bot's `bash` result, from where it can ask to widen. Each bot gets its own
//! port on 127.0.0.1, so a connection is known to be that bot's whatever the client sends; a
//! command learns its port from `HTTP_PROXY`/`HTTPS_PROXY`. The OS guard holds a fenced
//! command's direct connections to the machine itself (macOS) or to unprivileged ports (Linux),
//! so a client that ignores the variables fails instead of going around the proxy.
//!
//! Only clients that honor those variables come through (curl, git over HTTPS, package
//! managers, most SDKs). Node's built-in `fetch` reads them only with `NODE_USE_ENV_PROXY`,
//! which is set when the bots' `node` is 24 or later; Node 22 reads it too but prints an
//! experimental warning in every process, so there it is left unset. SSH, raw sockets and DNS
//! do not come through; nor does a server that already runs behind a proxy of its own, whose
//! bots keep using that one.

mod proxy;
mod recorder;
mod verdict;

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

use sqlx::SqlitePool;
use tokio::{net::TcpListener, sync::Mutex};
use tokio_util::sync::CancellationToken;

pub use recorder::list;
pub(crate) use verdict::set_own_host;

/// How often counted connections are written.
const FLUSH_EVERY: Duration = Duration::from_secs(30);

/// Variables that already send this server's own traffic through a proxy.
const UPSTREAM_PROXY_ENV: &[&str] = &[
    "HTTP_PROXY",
    "http_proxy",
    "HTTPS_PROXY",
    "https_proxy",
    "ALL_PROXY",
    "all_proxy",
];

pub(crate) struct EgressProxy {
    recorder: Arc<recorder::Recorder>,
    /// Off when the server already has a proxy: a direct connection from here could fail
    /// where the command's own connection through that proxy worked.
    enabled: bool,
    /// The bots' `node` sends `fetch` through the proxy without a warning when asked to.
    node_env_proxy: AtomicBool,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// Set while [`EgressProxy::run`] runs.
    cancel: Option<CancellationToken>,
    ports: HashMap<String, u16>,
}

impl EgressProxy {
    /// A proxy that runs unless this server's environment already names a proxy.
    pub(crate) fn new(pool: Arc<SqlitePool>) -> Self {
        let upstream = UPSTREAM_PROXY_ENV
            .iter()
            .find(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()));
        if let Some(name) = upstream {
            tracing::info!(
                variable = name,
                "egress log off: this server already sends its traffic through a proxy"
            );
        }
        Self::with_enabled(pool, upstream.is_none())
    }

    pub(crate) fn with_enabled(pool: Arc<SqlitePool>, enabled: bool) -> Self {
        Self {
            recorder: Arc::new(recorder::Recorder::new(pool)),
            enabled,
            node_env_proxy: AtomicBool::new(false),
            state: Mutex::default(),
        }
    }

    /// Accepts bots' connections until `cancel`, writing counts as it goes.
    pub(crate) async fn run(&self, cancel: CancellationToken) {
        if !self.enabled {
            return;
        }
        let node = node_major().await;
        self.node_env_proxy
            .store(node.is_some_and(|major| major >= 24), Ordering::Relaxed);
        self.state.lock().await.cancel = Some(cancel.clone());
        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = tokio::time::sleep(FLUSH_EVERY) => self.recorder.flush().await,
            }
        }
        let mut state = self.state.lock().await;
        state.cancel = None;
        state.ports.clear();
        drop(state);
        self.recorder.flush().await;
    }

    /// What a command `bot` runs adds to its environment: its proxy port, or nothing while the
    /// proxy is not running or its port could not be opened.
    pub(crate) async fn env_for(&self, bot: &str) -> Vec<(String, String)> {
        match self.port_for(bot).await {
            Some(port) => proxy_env(port, self.node_env_proxy.load(Ordering::Relaxed)),
            None => Vec::new(),
        }
    }

    async fn port_for(&self, bot: &str) -> Option<u16> {
        let mut state = self.state.lock().await;
        let cancel = state
            .cancel
            .clone()
            .filter(|cancel| !cancel.is_cancelled())?;
        if let Some(port) = state.ports.get(bot) {
            return Some(*port);
        }
        let listener = match TcpListener::bind(("127.0.0.1", 0)).await {
            Ok(listener) => listener,
            Err(error) => {
                tracing::warn!(%error, bot, "egress proxy port not opened; command runs without it");
                return None;
            }
        };
        let port = listener.local_addr().ok()?.port();
        state.ports.insert(bot.to_owned(), port);
        tokio::spawn(proxy::serve(
            listener,
            Arc::from(bot),
            self.recorder.clone(),
            cancel,
        ));
        Some(port)
    }

    /// The hosts the proxy refused `bot` since `since`, each once.
    pub(crate) async fn blocked_since(&self, bot: &str, since: std::time::Instant) -> Vec<String> {
        self.recorder.refused_since(bot, since)
    }

    /// Writes counted connections now (tests and shutdown).
    #[cfg(test)]
    pub(crate) async fn flush(&self) {
        self.recorder.flush().await;
    }
}

fn proxy_env(port: u16, node_env_proxy: bool) -> Vec<(String, String)> {
    let url = format!("http://127.0.0.1:{port}");
    let local = "localhost,127.0.0.1,::1".to_owned();
    let mut env = vec![
        ("HTTP_PROXY".to_owned(), url.clone()),
        ("HTTPS_PROXY".to_owned(), url.clone()),
        ("http_proxy".to_owned(), url.clone()),
        ("https_proxy".to_owned(), url),
        ("NO_PROXY".to_owned(), local.clone()),
        ("no_proxy".to_owned(), local),
    ];
    if node_env_proxy {
        env.push(("NODE_USE_ENV_PROXY".to_owned(), "1".to_owned()));
    }
    env
}

/// The major version of the `node` on the bots' `PATH`, if there is one.
async fn node_major() -> Option<u32> {
    let output = tokio::time::timeout(
        Duration::from_secs(10),
        tokio::process::Command::new("node")
            .arg("--version")
            .env("PATH", rushdino_agent::shell_runner::shell_path())
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    output
        .status
        .success()
        .then(|| parse_node_major(&String::from_utf8_lossy(&output.stdout)))
        .flatten()
}

/// `v24.11.1` -> 24.
fn parse_node_major(version: &str) -> Option<u32> {
    version
        .trim()
        .strip_prefix('v')?
        .split('.')
        .next()?
        .parse()
        .ok()
}

#[cfg(test)]
#[path = "egress_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "real_clients_tests.rs"]
mod real_clients;
