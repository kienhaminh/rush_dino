//! The recovery CLI engages the kill switch while the server is stopped by
//! writing the database; the server loads that state at start, and later CLI
//! calls go through the running server. Writes the transcript to
//! `$CARGO_TARGET_TMPDIR/kill_switch_cli.json`.
//!
//! Failure modes this guards:
//! - the CLI needs a running server to engage the switch;
//! - the CLI writes a database other than the one under `RUSHDINO_HOME`;
//! - the server ignores a state written while it was down;
//! - the CLI bypasses a running server, leaving its in-memory switch stale.
use std::{path::Path, process::Command, sync::Arc};

use rushdino_common::{db, init, AppConfig, CredentialsConfig};
use serde_json::{json, Value};

const SECRET: &str = "kill-switch-cli-secret";

fn cli(home: &Path, args: &[&str]) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_rushdino"))
        .env("RUSHDINO_HOME", home)
        .args(["kill-switch"])
        .args(args)
        .arg("--json")
        .output()
        .expect("run rushdino");
    assert!(
        output.status.success(),
        "rushdino kill-switch {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("JSON output")
}

#[tokio::test]
async fn cli_engages_the_switch_while_the_server_is_stopped() {
    let home = tempfile::tempdir().expect("temp home");
    let home = home.path();
    init::ensure_rushdino_dir_at(home).expect("create home");
    let port = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("free port");
        listener.local_addr().expect("addr").port()
    };
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    config.host = "127.0.0.1".to_owned();
    config.port = port;
    config.data_dir = home.to_path_buf();
    config.db_path = home.join("data.db");
    config.security.hmac_auth_enabled = true;
    config
        .save_to_path(&home.join("config.toml"))
        .expect("save config");
    let credentials = CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        ..Default::default()
    };
    credentials
        .save_to_path(&home.join("credentials.toml"))
        .expect("save credentials");

    let engaged = cli(home, &["engage"]);
    assert_eq!(engaged["via"], "database", "{engaged}");
    assert_eq!(engaged["engaged"], true, "{engaged}");
    assert_eq!(engaged["changedBy"], "operator:cli", "{engaged}");

    let pool = Arc::new(
        db::open_and_migrate(&config.db_path)
            .await
            .expect("open db"),
    );
    let (app, _state) = rushdino_server::build_app_with_state(
        Arc::new(config),
        Arc::new(credentials),
        home.join("config.toml"),
        home.join("credentials.toml"),
        pool,
    )
    .await
    .expect("build server");
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .expect("bind server port");
    tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });

    let home_owned = home.to_path_buf();
    let status = tokio::task::spawn_blocking(move || cli(&home_owned, &["status"]))
        .await
        .expect("status");
    assert_eq!(status["via"], "server", "{status}");
    assert_eq!(status["engaged"], true, "{status}");
    assert_eq!(status["changedBy"], "operator:cli", "{status}");
    assert_eq!(status["changedAt"], engaged["changedAt"], "{status}");

    let home_owned = home.to_path_buf();
    let released = tokio::task::spawn_blocking(move || cli(&home_owned, &["release"]))
        .await
        .expect("release");
    assert_eq!(released["via"], "server", "{released}");
    assert_eq!(released["engaged"], false, "{released}");
    assert_eq!(released["changedBy"], "operator:api", "{released}");

    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("kill_switch_cli.json");
    std::fs::write(
        &path,
        serde_json::to_string_pretty(&json!({
            "engageWhileStopped": engaged,
            "statusFromServer": status,
            "releaseThroughServer": released,
        }))
        .unwrap(),
    )
    .expect("write artifact");
}
