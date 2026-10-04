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

/// Moves `conversation`'s Epoch binding to before `window`, as if the
/// scheduled window passed after the binding.
pub async fn bind_before_window(
    home: &Path,
    conversation: &str,
    window: chrono::DateTime<chrono::Local>,
) {
    let bound_at = (window - chrono::Duration::minutes(1)).with_timezone(&chrono::Utc);
    let moved =
        sqlx::query("UPDATE conversation_epochs SET bound_at = ? WHERE conversation_id = ?")
            .bind(bound_at.to_rfc3339())
            .bind(conversation)
            .execute(&open_db(home).await)
            .await
            .expect("move the Epoch binding");
    assert_eq!(
        moved.rows_affected(),
        1,
        "{conversation} has no Epoch binding"
    );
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
    let mut command = tokio::process::Command::new("/usr/bin/sandbox-exec");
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
    pub async fn kill(mut self) {
        self.child.kill().await.expect("kill server");
    }
}
