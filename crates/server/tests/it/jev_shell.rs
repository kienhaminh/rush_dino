//! With a TypeSafe key, Jev rates each shell command before it runs: a command it rates risky waits for
//! the user's OK in Main's chat, any other runs without a question.
//!
//! The server runs as a child process with `TYPESAFE_ENDPOINT` pointed at a mock Jev, so this also proves
//! the server wires its Jev client into the `bash` gate.
//!
//! Failure modes this guards:
//! - the server's `bash` gate never reaches Jev, so a hidden destructive command runs unasked;
//! - a command Jev rates safe asks, or one it rates risky runs without a question;
//! - Jev is sent the wrong key, or not told the workspace;
//! - Deny still runs the command, or Allow does not.
//!
//! Writes `jev_shell.json` to `$CARGO_TARGET_TMPDIR`.
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use axum::{extract::State, http::HeaderMap, routing::post, Json, Router};
use reqwest::Method;
use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};

use crate::support::{
    server::{start_server_with_env, write_artifact},
    signed::{OwnedServer, Signed},
    tool_llm::serve_llm,
};

const SECRET: &str = "jev-shell-operator-secret";
const JEV_KEY: &str = "jev-shell-key";

type Seen = Arc<Mutex<Vec<(Option<String>, Value)>>>;

/// The shell-command questions Jev got; it is asked about memory, tools and tool calls too.
fn shell_questions(seen: &Seen) -> Vec<(Option<String>, Value)> {
    seen.lock()
        .unwrap()
        .iter()
        .filter(|(_, request)| request["questions"]["risky"].is_object())
        .cloned()
        .collect()
}

async fn jev(
    State(seen): State<Seen>,
    headers: HeaderMap,
    Json(request): Json<Value>,
) -> Json<Value> {
    let key = headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let command = request["state"]["command"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    seen.lock().unwrap().push((key, request));
    let risk = if command.contains("wipe-everything") {
        0.9
    } else {
        0.03
    };
    Json(json!({
        "model": "jev-latest",
        "answers": {"risky": {"type": "noul", "noul": risk}},
        "usage": {"input_tokens": 10, "output_tokens": 1},
    }))
}

async fn run(api: &Signed, command: &str, decisions: &[&str]) -> Vec<Value> {
    let steps = json!({"steps": [[{"tool": "bash", "args": {"command": command}}]]});
    let (status, run) = api
        .call(
            Method::POST,
            "/api/runs",
            Some(json!({"message": steps.to_string(), "conversationId": "desktop"})),
        )
        .await;
    assert!(status.is_success(), "{run}");
    let id = run["id"].as_str().expect("run id").to_owned();
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut cards = Vec::new();
    loop {
        let pending = api.get("/api/input-requests").await;
        if let Some(card) = pending["items"].as_array().and_then(|items| items.first()) {
            let decision = decisions
                .get(cards.len())
                .unwrap_or_else(|| panic!("a question nobody expected: {card}"));
            let (status, answered) = api
                .call(
                    Method::POST,
                    &format!(
                        "/api/input-requests/{}",
                        card["requestId"].as_str().expect("request id")
                    ),
                    Some(json!({"status": "submitted", "values": {"decision": decision}})),
                )
                .await;
            assert!(status.is_success(), "{answered}");
            cards.push(card.clone());
            continue;
        }
        let waited = api
            .get(&format!(
                "/api/runs/{id}/wait?timeoutMs=200&requireTerminal=true"
            ))
            .await;
        let state = waited["state"].as_str().unwrap_or_default().to_owned();
        if matches!(state.as_str(), "completed" | "failed" | "aborted") {
            assert_eq!(state, "completed", "run {id}");
            break;
        }
        assert!(Instant::now() < deadline, "run {id} stuck in {state}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(cards.len(), decisions.len(), "questions asked: {cards:?}");
    cards
}

#[tokio::test]
async fn the_server_asks_when_jev_rates_a_command_risky() {
    let home = tempfile::tempdir().expect("temp home");
    let work = tempfile::tempdir().expect("work dir");
    let (llm, llm_server) = serve_llm().await;
    let seen = Seen::default();
    let jev_server = OwnedServer::start(
        Router::new()
            .route("/jev", post(jev))
            .with_state(seen.clone()),
    )
    .await;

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
    config.default_profile_id = Some("recorded".to_owned());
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
        typesafe_api_key: Some(JEV_KEY.to_owned()),
        ..Default::default()
    }
    .save_to_path(&home.path().join("credentials.toml"))
    .expect("save credentials");
    std::fs::write(
        home.path().join("agents").join("software-engineer.md"),
        "---\nname: software-engineer\ndescription: Offline agent\n---\n\nYou are the offline test agent.\n",
    )
    .expect("seed agent");

    let endpoint = format!("{}/jev", jev_server.base);
    let server = start_server_with_env(
        home.path(),
        port,
        SECRET,
        &[("TYPESAFE_ENDPOINT", &endpoint)],
    )
    .await;
    let mut outcomes = Vec::new();

    let safe = work.path().join("safe.txt");
    let cards = run(&server.api, &format!("echo kept > {}", safe.display()), &[]).await;
    assert!(cards.is_empty());
    assert_eq!(std::fs::read_to_string(&safe).unwrap().trim(), "kept");
    {
        let asked = shell_questions(&seen);
        assert_eq!(asked.len(), 1, "Jev was asked {asked:?}");
        assert_eq!(
            asked[0].0.as_deref(),
            Some(format!("Bearer {JEV_KEY}").as_str())
        );
        assert_eq!(asked[0].1["questions"]["risky"]["type"], "noul");
        let workspace = asked[0].1["state"]["workspace"]
            .as_str()
            .expect("workspace");
        assert_eq!(
            std::path::Path::new(workspace).canonicalize().unwrap(),
            home.path().canonicalize().unwrap()
        );
    }
    outcomes.push(
        json!({"command": "echo kept > file", "jev": "safe", "user_asked": false, "ran": true}),
    );

    let cards = run(&server.api, "ls", &[]).await;
    assert!(cards.is_empty());
    assert_eq!(
        shell_questions(&seen).len(),
        1,
        "a plain command was sent to Jev"
    );

    let risky = work.path().join("wipe-everything.txt");
    let command = format!("echo ran > {}", risky.display());
    let cards = run(&server.api, &command, &["deny"]).await;
    let spec = &cards[0]["payload"]["spec"];
    assert_eq!(spec["title"], "Main wants to run a risky command");
    assert!(
        spec["description"]
            .as_str()
            .unwrap()
            .contains("could do harm that cannot be undone"),
        "{spec}"
    );
    assert!(!risky.exists(), "Deny ran the command");
    outcomes.push(json!({"command": "risky by Jev", "jev": "risky", "user_asked": true, "decision": "deny", "ran": false}));

    let cards = run(&server.api, &command, &["allow"]).await;
    assert_eq!(cards.len(), 1);
    assert_eq!(std::fs::read_to_string(&risky).unwrap().trim(), "ran");
    outcomes.push(json!({"command": "risky by Jev", "jev": "risky", "user_asked": true, "decision": "allow", "ran": true}));

    assert_eq!(shell_questions(&seen).len(), 3);
    assert!(!llm.requests.lock().unwrap().is_empty());
    write_artifact("jev_shell.json", &json!({"outcomes": outcomes}));
    server.kill().await;
}
