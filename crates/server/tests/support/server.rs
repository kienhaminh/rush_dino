//! A `rushdino-server` child process and polling/artifact helpers for E2E tests.
use std::{path::Path, time::Duration};

use serde_json::Value;

use super::signed::Signed;

pub async fn wait_until<T, F, Fut>(what: &str, mut probe: F) -> T
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Option<T>>,
{
    for _ in 0..300 {
        if let Some(value) = probe().await {
            return value;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("timed out waiting for {what}");
}

pub async fn open_db(home: &Path) -> sqlx::SqlitePool {
    rushdino_common::db::init_pool(&home.join("data.db"))
        .await
        .expect("open database")
}

pub fn write_artifact(name: &str, artifact: &Value) {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::write(&path, serde_json::to_string_pretty(artifact).unwrap()).expect("write artifact");
}

pub struct ServerProcess {
    child: tokio::process::Child,
    pub api: Signed,
}

/// Spawns `rushdino-server` on an initialized `home` and waits for `/healthz`.
pub async fn start_server(home: &Path, port: u16, secret: &str) -> ServerProcess {
    start_server_with_env(home, port, secret, &[]).await
}

/// Like `start_server`, with `envs` set in the server's environment.
pub async fn start_server_with_env(
    home: &Path,
    port: u16,
    secret: &str,
    envs: &[(&str, &str)],
) -> ServerProcess {
    let command = tokio::process::Command::new(env!("CARGO_BIN_EXE_rushdino-server"));
    spawn_server(command, home, port, secret, envs).await
}

/// Like `start_server`, with the server unable to run `sandbox-exec`, as when it is missing or blocked.
pub async fn start_server_without_sandbox_exec(
    home: &Path,
    port: u16,
    secret: &str,
) -> ServerProcess {
    let mut command = tokio::process::Command::new(rushdino_security::confinement::SANDBOX_EXEC);
    command.args([
        "-p",
        "(version 1)(allow default)(deny process-exec* (literal \"/usr/bin/sandbox-exec\"))",
        env!("CARGO_BIN_EXE_rushdino-server"),
    ]);
    spawn_server(command, home, port, secret, &[]).await
}

async fn spawn_server(
    mut command: tokio::process::Command,
    home: &Path,
    port: u16,
    secret: &str,
    envs: &[(&str, &str)],
) -> ServerProcess {
    // A `RUSHDINO_*` variable overrides config, and could point the server at another home's files.
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("RUSHDINO_") {
            command.env_remove(name);
        }
    }
    let child = command
        .env("RUSHDINO_HOME", home)
        .env("RUST_LOG", "warn")
        .envs(envs.iter().copied())
        .kill_on_drop(true)
        .spawn()
        .expect("spawn rushdino-server");
    let api = Signed::new(format!("http://127.0.0.1:{port}"), secret);
    wait_until("server to answer /healthz", || async {
        api.healthy().await.then_some(())
    })
    .await;
    ServerProcess { child, api }
}

impl ServerProcess {
    /// Kills the server as a crash would, leaving this handle to be replaced.
    pub async fn crash(&mut self) {
        self.child.kill().await.expect("kill server");
    }

    pub async fn kill(mut self) {
        self.child.kill().await.expect("kill server");
    }
}
