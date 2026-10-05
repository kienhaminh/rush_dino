//! Where the shell sandbox cannot be applied, every `bash` command that is not plainly read-only waits
//! for the user in Main's chat, and `/healthz` says so.
//!
//! The server runs under a profile that forbids running `sandbox-exec`, so the probe it makes at start
//! fails, as when `sandbox-exec` is missing or blocked.
//!
//! Failure modes this guards:
//! - `/healthz` claims a sandbox the server cannot apply, or denies one it can;
//! - a command writes a file with no question and no sandbox to stop it;
//! - Deny still runs the command, or Allow does not run it, or it runs fenced anyway;
//! - a read-only command (`ls`) asks, so the unsandboxed policy makes every look at a file wait for a person;
//! - the card hides why it asks.
//!
//! Skips where the test process itself cannot apply a sandbox. Writes `shell_unfenced.json` to
//! `$CARGO_TARGET_TMPDIR`.
use rushdino_agent::seatbelt;
use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::json;

use crate::support::{
    server::{start_server_without_sandbox_exec, write_artifact},
    shell_run::run_bash,
    tool_llm::serve_llm,
};

const SECRET: &str = "shell-unfenced-operator-secret";

#[tokio::test]
async fn an_unsandboxed_server_asks_before_each_command_that_can_write() {
    if !seatbelt::available() {
        return;
    }
    let home = tempfile::tempdir().expect("temp home");
    let outside = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("shell_unfenced");
    let _ = std::fs::remove_dir_all(&outside);
    std::fs::create_dir_all(&outside).expect("outside dir");
    let (_llm, llm_server) = serve_llm().await;
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("home");
    let mut config =
        AppConfig::load_from_path(&home.path().join("config.toml")).expect("load config");
    config.profiles = vec![ProviderProfile {
        id: "recorded".to_owned(),
        name: "recorded".to_owned(),
        provider_kind: Provider::Ollama,
        auth_method: AuthMethod::None,
        default_model: "recorded".to_owned(),
        base_url: Some(llm_server.base.clone()),
    }];
    config.background_model = Some(rushdino_common::config::BackgroundModel::new(
        "recorded".to_owned(),
        "recorded".to_owned(),
    ));
    config.security.hmac_auth_enabled = true;
    config.knowledge_graph.enabled = false;
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .expect("free port")
        .local_addr()
        .expect("addr")
        .port();
    config.host = "127.0.0.1".to_owned();
    config.port = port;
    config
        .save_to_path(&home.path().join("config.toml"))
        .expect("save config");
    CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        ..Default::default()
    }
    .save_to_path(&home.path().join("credentials.toml"))
    .expect("save credentials");
    std::fs::write(
        home.path().join("agents").join("software-engineer.md"),
        "---\nname: software-engineer\ndescription: Offline agent\n---\n\nYou are the offline test agent.\n",
    )
    .expect("seed agent");
    let server = start_server_without_sandbox_exec(home.path(), port, SECRET).await;
    let mut outcomes = Vec::new();

    let health = server.api.get("/healthz").await;
    assert_eq!(health["shell_sandbox"], false, "{health}");

    let cards = run_bash(&server.api, "ls", &[]).await;
    assert!(cards.is_empty(), "a read-only command asked: {cards:?}");
    outcomes.push(json!({"command": "ls", "user_asked": false, "ran": true}));

    let denied = outside.join("denied.txt");
    let cards = run_bash(
        &server.api,
        &format!("echo no > {}", denied.display()),
        &["deny"],
    )
    .await;
    let spec = &cards[0]["payload"]["spec"];
    assert_eq!(spec["title"], "Main wants to run a risky command");
    assert!(
        spec["description"]
            .as_str()
            .unwrap()
            .contains("runs without the shell sandbox"),
        "{spec}"
    );
    assert!(!denied.exists(), "Deny ran the command");
    outcomes.push(
        json!({"command": "echo no > file", "user_asked": true, "decision": "deny", "ran": false}),
    );

    let allowed = outside.join("allowed.txt");
    let cards = run_bash(
        &server.api,
        &format!("echo yes > {}", allowed.display()),
        &["allow"],
    )
    .await;
    assert_eq!(cards.len(), 1);
    assert_eq!(
        std::fs::read_to_string(&allowed).unwrap().trim(),
        "yes",
        "an allowed command did not run, or ran inside a fence"
    );
    outcomes.push(json!({"command": "echo yes > file outside the workspace", "user_asked": true, "decision": "allow", "ran": true}));

    write_artifact("shell_unfenced.json", &json!({"outcomes": outcomes}));
    server.kill().await;
}
