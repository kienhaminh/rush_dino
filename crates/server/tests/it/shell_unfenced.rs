//! Where the shell sandbox cannot be applied, every `bash` command waits for the user in Main's chat
//! unless it is plainly read-only and reads no file contents, and `/healthz` says so.
//!
//! The server cannot apply the fence: on macOS a profile forbids running `sandbox-exec`, on Linux a
//! seccomp filter fails Landlock's system calls, as when the mechanism is missing or blocked.
//!
//! Failure modes this guards:
//! - `/healthz` claims a sandbox the server cannot apply, or denies one it can;
//! - a read-only program reads the runtime's credentials through a glob or a variable with no
//!   question and no sandbox to stop it (ADR 0017);
//! - a command writes a file with no question and no sandbox to stop it;
//! - Deny still runs the command, or Allow does not run it, or it runs fenced anyway;
//! - a command that reads no contents (`ls`) asks, so every look at a folder waits for a person;
//! - the card hides why it asks;
//! - the operator's secret, set in the server's environment, reaches the agent's shell.
//!
//! Skips where the test process itself cannot apply a sandbox. Writes `shell_unfenced.json` to
//! `$CARGO_TARGET_TMPDIR`.
use rushdino_agent::seatbelt;
use rushdino_common::{
    AppConfig, CredentialsConfig,
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
};
use serde_json::json;

use crate::support::{
    server::{start_server_without_shell_fence, write_artifact},
    shell_run::run_bash,
    tool_llm::serve_llm,
};

const SECRET: &str = "shell-unfenced-operator-secret";

#[tokio::test]
async fn an_unsandboxed_server_asks_before_each_command_that_can_write() {
    if seatbelt::shell_fence().is_none() {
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
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some(format!("{}/v1", llm_server.base)),
    }];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "recorded".to_owned(),
        model: "recorded".to_owned(),
    });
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
    let mut credentials = CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        ..Default::default()
    };
    credentials.profiles.insert(
        "recorded".to_owned(),
        ProfileSecrets {
            api_key: Some("recorded-test-key".to_owned()),
            ..Default::default()
        },
    );
    credentials
        .save_to_path(&home.path().join("credentials.toml"))
        .expect("save credentials");
    std::fs::write(
        home.path().join("agents").join("software-engineer.md"),
        "---\nname: software-engineer\ndescription: Offline agent\n---\n\nYou are the offline test agent.\n",
    )
    .expect("seed agent");
    let server = start_server_without_shell_fence(
        home.path(),
        port,
        SECRET,
        &[(rushdino_common::config::API_SECRET_ENV, SECRET)],
    )
    .await;
    let mut outcomes = Vec::new();

    let health = server.api.get("/healthz").await;
    assert_eq!(health["shell_sandbox"], false, "{health}");
    assert_eq!(health["shell_fence"], "unavailable", "{health}");

    let leaked = outside.join("leaked.txt");
    for command in [
        format!("cat {}/cred* > {}", home.path().display(), leaked.display()),
        format!(
            "grep -r api_secret {} > {}",
            home.path().display(),
            leaked.display()
        ),
    ] {
        let cards = run_bash(&server.api, &command, &["deny"]).await;
        assert_eq!(cards.len(), 1, "{command} ran unasked");
        assert!(!leaked.exists(), "{command} ran");
        outcomes.push(
            json!({"command": command, "user_asked": true, "decision": "deny", "ran": false}),
        );
    }

    // An explicit credential path is refused before the risk approval stage.
    let command = format!(
        "head $RUSHDINO_HOME/credentials.toml > {}",
        leaked.display()
    );
    let cards = run_bash(&server.api, &command, &[]).await;
    assert!(cards.is_empty());
    assert!(!leaked.exists(), "the credential read ran");
    outcomes.push(json!({"command": command, "user_asked": false, "ran": false}));

    let cards = run_bash(&server.api, "ls", &[]).await;
    assert!(cards.is_empty(), "a read-only command asked: {cards:?}");
    outcomes.push(json!({"command": "ls", "user_asked": false, "ran": true}));

    let env = outside.join("env.txt");
    let cards = run_bash(
        &server.api,
        &format!(
            "echo \"secret=${{{}:-none}}\" > {}",
            rushdino_common::config::API_SECRET_ENV,
            env.display()
        ),
        &["allow"],
    )
    .await;
    assert_eq!(cards.len(), 1);
    assert_eq!(
        std::fs::read_to_string(&env).unwrap().trim(),
        "secret=none",
        "the operator's secret reached the shell"
    );
    outcomes.push(json!({"command": "echo $RUSH_DINO_API_SECRET", "user_asked": true, "decision": "allow", "secret_in_env": false}));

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
