//! Opt-in live subscription smoke tests. Build the production CLI with
//! `cargo build -p rushdino-cli` first, then run:
//! `cargo test -p rushdino-server --test it group_live -- --ignored --nocapture`
//! This uses the operator's ready Codex subscription and consumes quota. RushDino's
//! home, database, bots and messages are temporary; Codex may retain session logs.
use std::time::{Duration, Instant};

use reqwest::Method;
use rushdino_common::{AppConfig, CredentialsConfig};
use serde_json::json;

use crate::support;

async fn start(home: &std::path::Path) -> (support::server::ServerProcess, String) {
    rushdino_common::init::ensure_rushdino_dir_at(home).unwrap();
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).unwrap();
    let port = support::free_port();
    config.host = "127.0.0.1".into();
    config.port = port;
    config.dreaming.scheduled = false;
    config.save_to_path(&home.join("config.toml")).unwrap();
    let secret = "live-group-test-only-secret";
    CredentialsConfig {
        api_secret: Some(secret.into()),
        ..Default::default()
    }
    .save_to_path(&home.join("credentials.toml"))
    .unwrap();
    let server = support::server::start_production_server_with_env(home, port, secret, &[]).await;
    let profiles = server.api.get("/api/profiles").await;
    assert!(
        profiles
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["id"] == "cli:codex"),
        "No ready cli:codex subscription discovered by RushDino"
    );
    let models = server.api.get("/api/providers/cli:codex/models").await;
    let model = models
        .as_array()
        .and_then(|m| m.first())
        .and_then(|m| m["id"].as_str())
        .expect("Codex discovery returned no model")
        .to_owned();
    server
        .api
        .send(
            Method::PATCH,
            "/api/config",
            json!({"chat_model_choice": {"profile_id":"cli:codex", "model":model}}),
        )
        .await;
    (server, model)
}

#[tokio::test]
#[ignore = "uses the operator's real Codex subscription and consumes quota"]
async fn mentioned_group_members_answer_via_codex_subscription() {
    let home = tempfile::tempdir().unwrap();
    let (server, model) = start(home.path()).await;

    let mut ids = Vec::new();
    for name in ["live-alpha", "live-beta"] {
        let bot = server.api.post("/api/agents", json!({
            "name":name, "description":"Synthetic group smoke test",
            "systemPrompt":"Answer the operator's message briefly. Do not use tools or address other bots.",
            "inboxEnabled":true, "greet":false, "create":true
        })).await;
        ids.push(bot["id"].as_str().expect("bot id").to_owned());
    }
    let group = server
        .api
        .post(
            "/api/groups",
            json!({"title":"Synthetic live test", "lead":ids[0], "members":ids}),
        )
        .await;
    let path = format!("/api/groups/{}", group["id"].as_str().expect("group id"));
    for (name, id) in ["live-alpha", "live-beta"].iter().zip(&ids) {
        let post = server
            .api
            .post(
                &format!("{path}/messages"),
                json!({
                    "body":format!("@{name} Reply with a short greeting. This is a synthetic test.")
                }),
            )
            .await;
        let post_id = post["id"].as_str().expect("post id");
        let deliveries = post["deliveries"].as_array().expect("deliveries");
        assert_eq!(deliveries.len(), 1);
        assert_eq!(deliveries[0]["botId"], *id);
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            let view = server.api.get(&path).await;
            if view["messages"].as_array().unwrap().iter().any(|m| {
                m["parentId"] == post_id
                    && m["author"] == *id
                    && m["body"].as_str().is_some_and(|s| !s.trim().is_empty())
            }) {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "no response from {name}; group: {view}"
            );
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        eprintln!("{name} answered via cli:codex model {model}");
    }
    server.kill().await;
}

#[tokio::test]
#[ignore = "uses the operator's real Codex subscription and consumes quota"]
async fn colleagues_handoff_and_settle_via_codex_subscription() {
    let home = tempfile::tempdir().unwrap();
    let (server, model) = start(home.path()).await;
    let mut ids = Vec::new();
    for (name, instructions) in [
        ("live-alpha", "When asked to estimate an order, ask @live-beta for a recommendation. Once live-beta responds, output exactly [NO_REPLY]. Do not use tools."),
        ("live-beta", "When asked for an order estimate, answer @live-alpha briefly with your recommendation. Do not use tools."),
    ] {
        let bot = server.api.post("/api/agents", json!({
            "name":name, "description":"Synthetic stock planning colleague", "systemPrompt":instructions,
            "inboxEnabled":true, "greet":false, "create":true
        })).await;
        ids.push(bot["id"].as_str().expect("bot id").to_owned());
    }
    let group = server
        .api
        .post(
            "/api/groups",
            json!({"title":"Synthetic stock planning", "lead":ids[0], "members":ids}),
        )
        .await;
    let path = format!("/api/groups/{}", group["id"].as_str().expect("group id"));
    let post = server.api.post(&format!("{path}/messages"), json!({
        "body":"@live-alpha We have 20 units in stock and expect to sell 50. Ask live-beta how many more to order."
    })).await;
    assert_eq!(post["deliveries"].as_array().unwrap().len(), 1);
    assert_eq!(post["deliveries"][0]["botId"], ids[0]);
    let deadline = Instant::now() + Duration::from_secs(150);
    loop {
        let view = server.api.get(&path).await;
        let messages = view["messages"].as_array().unwrap();
        assert!(messages.len() <= 3, "unexpected handoff loop: {view}");
        if messages.len() == 3 {
            assert_eq!(messages[1]["author"], ids[0], "{view}");
            assert_eq!(messages[1]["parentId"], messages[0]["id"], "{view}");
            assert_eq!(messages[1]["deliveries"][0]["botId"], ids[1], "{view}");
            assert_eq!(messages[2]["author"], ids[1], "{view}");
            assert_eq!(messages[2]["parentId"], messages[1]["id"], "{view}");
            if messages[2]["deliveries"].as_array().is_some_and(|d| {
                d.len() == 1 && d[0]["botId"] == ids[0] && d[0]["state"] == "processed"
            }) {
                eprintln!(
                    "Handoff via {model}: alpha: {}; beta: {}",
                    messages[1]["body"], messages[2]["body"]
                );
                break;
            }
        }
        assert!(Instant::now() < deadline, "handoff did not settle: {view}");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    server.kill().await;
}

/// One message with work for two roles: the bots split it without being named, and the lead
/// closes it. The message shares no word with any role, so only a model that read it can tell who
/// it is for. Prints the chat, so the wording can be read as well.
#[tokio::test]
#[ignore = "uses the operator's real Codex subscription and consumes quota"]
async fn bots_split_a_message_via_codex_subscription() {
    let home = tempfile::tempdir().unwrap();
    let (server, model) = start(home.path()).await;
    let mut ids = Vec::new();
    for (name, role) in [
        ("lyrics", "Writes song lyrics and nothing else"),
        (
            "drums",
            "Writes drum patterns as text grids and nothing else",
        ),
        ("legal", "Reviews contracts and nothing else"),
    ] {
        let bot = server
            .api
            .post(
                "/api/agents",
                json!({
                    "name":name, "description":role, "systemPrompt":format!("You are {name}. {role}."),
                    "inboxEnabled":true, "greet":false, "create":true
                }),
            )
            .await;
        ids.push(bot["id"].as_str().expect("bot id").to_owned());
    }
    let group = server
        .api
        .post(
            "/api/groups",
            json!({"title":"Synthetic song", "members":ids}),
        )
        .await;
    let path = format!("/api/groups/{}", group["id"].as_str().expect("group id"));
    server
        .api
        .post(
            &format!("{path}/messages"),
            json!({"body":"Viết cho mình bốn câu hát về mưa ngay trong chat này, rồi thêm một ô nhịp trống khớp với nhịp câu hát."}),
        )
        .await;
    let started = Instant::now();
    let deadline = started + Duration::from_secs(600);
    let mut heard = None;
    let view = loop {
        let view = server.api.get(&path).await;
        if view["round"]["listening"] == false {
            heard.get_or_insert_with(|| started.elapsed());
        }
        if !matches!(view["round"]["state"].as_str(), Some("open" | "pausing")) {
            break view;
        }
        assert!(Instant::now() < deadline, "the work did not end: {view}");
        tokio::time::sleep(Duration::from_secs(1)).await;
    };
    eprintln!("Split via cli:codex model {model}, speakers picked after {heard:?}:");
    for message in view["messages"].as_array().unwrap() {
        eprintln!("- {}: {}", message["author"], message["body"]);
    }
    assert_eq!(view["round"]["state"], "done", "{view}");
    let mut owners: Vec<_> = view["round"]["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|part| part["owner"].as_str().unwrap_or_default())
        .collect();
    owners.sort_unstable();
    owners.dedup();
    assert_eq!(owners.len(), 2, "two roles, one part each: {view}");
    assert!(
        !view["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|message| message["author"] == ids[2]),
        "a role the message does not concern stays silent: {view}"
    );
    server.kill().await;
}
