//! An agent's model tier decides which model its delegated and inbox turns run on. A mock
//! OpenAI-compatible provider records the `model` of every request, on a profile whose default
//! model is `gpt-6-sol`. Evidence goes to `$CARGO_TARGET_TMPDIR/model_tiers.json`.
//!
//! Failure modes this guards:
//! - a tier is stored but the turn still runs on the profile's default model;
//! - the pinned model loses to the tier, or the tier loses to the default;
//! - only one of the two paths (delegation, inbox) honours it;
//! - an agent with no tier stops inheriting the profile's default;
//! - the API reports a model other than the one a turn used;
//! - a tier or a pinned name runs a costlier model than the caller's (`deep` or `gpt-6-astra` under
//!   a `gpt-6-sol` default).
use crate::support;

use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{extract::State, routing::post, Json, Router};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use support::signed::{serve, Signed};

const SECRET: &str = "model-tiers-secret";
const INBOX_INTRO: &str = "You received an inter-agent inbox message.";
const DEFAULT_MODEL: &str = "gpt-6-sol";

#[derive(Clone, Default)]
struct Mock {
    requests: Arc<Mutex<Vec<(String, Value)>>>,
}

impl Mock {
    fn bodies(&self, label: &str) -> Vec<Value> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(l, _)| l == label)
            .map(|(_, body)| body.clone())
            .collect()
    }

    async fn wait_for(&self, label: &str, count: usize) -> Vec<Value> {
        for _ in 0..200 {
            let bodies = self.bodies(label);
            if bodies.len() >= count {
                return bodies;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("fewer than {count} {label} requests");
    }
}

fn text_of(message: &Value) -> String {
    match &message["content"] {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part["text"].as_str())
            .collect(),
        _ => String::new(),
    }
}

fn reply(content: &str, tool: Option<(&str, &str)>) -> String {
    let delta = match tool {
        None => json!({"id": "x", "object": "chat.completion.chunk",
            "choices": [{"index": 0, "delta": {"content": content}, "finish_reason": "stop"}]}),
        Some((name, arguments)) => json!({"id": "x", "object": "chat.completion.chunk",
            "choices": [{"index": 0, "delta": {"tool_calls": [{"index": 0,
                "id": format!("call_{}", uuid::Uuid::new_v4().simple()), "type": "function",
                "function": {"name": name, "arguments": arguments}}]}, "finish_reason": "tool_calls"}]}),
    };
    let usage = json!({"id": "x", "object": "chat.completion.chunk", "choices": [],
        "usage": {"prompt_tokens": 100, "completion_tokens": 10, "total_tokens": 110}});
    format!("data: {delta}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
}

async fn completions(State(mock): State<Mock>, Json(body): Json<Value>) -> String {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let last = messages.last().cloned().unwrap_or_default();
    let last_text = text_of(&last);
    let (label, reply_body) = if last["role"] == "tool" {
        ("operator", reply("Done.", None))
    } else if last_text.starts_with(INBOX_INTRO) {
        ("inbox", reply("ack", None))
    } else if last_text.starts_with("task:") {
        ("delegate", reply("result", None))
    } else if let Some(call) = last_text.strip_prefix("call ") {
        let (tool, args) = call.split_once(' ').expect("call <tool> <args>");
        ("operator", reply("", Some((tool, args))))
    } else {
        ("operator", reply("Noted.", None))
    };
    mock.requests.lock().unwrap().push((label.to_owned(), body));
    reply_body
}

fn write_agent(home: &Path, name: &str, extra: &str, inbox: bool) {
    std::fs::write(
        home.join("agents").join(format!("{name}.md")),
        format!("---\nname: {name}\ndescription: probe agent\ntools: read, agent_inbox\ninbox_enabled: {inbox}\n{extra}---\n\nYou are {name}.\n"),
    )
    .expect("write agent");
}

#[tokio::test]
async fn an_agents_tier_decides_the_model_of_its_turns() {
    let home = tempfile::tempdir().expect("disposable home");
    let home = home.path();
    let mock = Mock::default();
    let mock_base = serve(
        Router::new()
            .route("/v1/chat/completions", post(completions))
            .with_state(mock.clone()),
    )
    .await;
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("create home");
    std::fs::write(home.join("IDENTITY.md"), "Name: Probe").expect("finish onboarding");
    std::fs::remove_file(home.join("BOOTSTRAP.md")).expect("finish onboarding");
    write_agent(home, "scout", "model_tier: fast\n", false);
    write_agent(home, "thinker", "model_tier: deep\n", false);
    write_agent(home, "plain", "", false);
    write_agent(home, "pinned", "model: gpt-4.1\nmodel_tier: fast\n", false);
    write_agent(home, "greedy", "model: gpt-6-astra\n", false);
    write_agent(home, "typo", "model_tier: medium\n", false);
    write_agent(home, "mailer", "model_tier: fast\n", true);

    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    config.profiles = vec![ProviderProfile {
        id: "tiers-mock".to_owned(),
        name: "tiers-mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        default_model: DEFAULT_MODEL.to_owned(),
        base_url: Some(format!("{mock_base}/v1")),
    }];
    config.security.hmac_auth_enabled = true;
    let mut credentials = CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        ..Default::default()
    };
    credentials.profiles.insert(
        "tiers-mock".to_owned(),
        ProfileSecrets {
            api_key: Some("test-key".to_owned()),
            ..Default::default()
        },
    );
    let app = support::build_test_app(home, config, credentials).await;
    let api = Signed::new(serve(app).await, SECRET);

    let mut evidence = serde_json::Map::new();
    for (agent, expected) in [
        ("scout", "gpt-6-luna"),
        ("thinker", DEFAULT_MODEL),
        ("plain", DEFAULT_MODEL),
        ("pinned", "gpt-4.1"),
        ("greedy", DEFAULT_MODEL),
        ("typo", DEFAULT_MODEL),
    ] {
        let before = mock.bodies("delegate").len();
        api.turn(
            "desktop",
            &format!(
                "call delegate {}",
                json!({"agent_name": agent, "task": "task:1"})
            ),
        )
        .await;
        let body = mock
            .bodies("delegate")
            .get(before)
            .cloned()
            .unwrap_or_else(|| {
                let last = mock.bodies("operator").last().cloned().unwrap_or_default();
                panic!(
                    "no delegated request for {agent}; the operator saw {}",
                    text_of(
                        &last["messages"]
                            .as_array()
                            .and_then(|m| m.last())
                            .cloned()
                            .unwrap_or_default()
                    )
                )
            });
        assert_eq!(body["model"], expected, "delegation to {agent}");
        evidence.insert(format!("delegate:{agent}"), body["model"].clone());
    }

    let before = mock.bodies("inbox").len();
    api.turn(
        "desktop",
        &format!(
            "call agent_inbox {}",
            json!({"action": "send", "from": "main", "to": "mailer", "content": "hello"})
        ),
    )
    .await;
    let inbox = mock.wait_for("inbox", before + 1).await[before].clone();
    assert_eq!(
        inbox["model"], "gpt-6-luna",
        "the inbox path honours the tier as well"
    );
    evidence.insert("inbox:mailer".into(), inbox["model"].clone());

    let listed = api.get("/api/agents").await;
    let item = |id: &str| {
        listed["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["id"] == id)
            .cloned()
            .unwrap_or_else(|| panic!("{id} listed"))
    };
    for (agent, tier, resolved, source) in [
        ("scout", json!("fast"), "gpt-6-luna", "tier"),
        ("thinker", json!("deep"), DEFAULT_MODEL, "tier"),
        ("greedy", Value::Null, DEFAULT_MODEL, "tier"),
        ("plain", Value::Null, DEFAULT_MODEL, "default"),
        ("pinned", json!("fast"), "gpt-4.1", "pinned"),
    ] {
        let entry = item(agent);
        assert_eq!(entry["modelTier"], tier, "{agent}");
        assert_eq!(entry["resolvedModel"], resolved, "{agent}");
        assert_eq!(entry["modelSource"], source, "{agent}");
    }
    evidence.insert("api".into(), listed["items"].clone());
    std::fs::write(
        Path::new(env!("CARGO_TARGET_TMPDIR")).join("model_tiers.json"),
        serde_json::to_string_pretty(&Value::Object(evidence)).unwrap(),
    )
    .unwrap();
}
