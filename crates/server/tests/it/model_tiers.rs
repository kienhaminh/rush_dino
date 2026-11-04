//! Custom endpoints run Main's delegated and assigned work on its originating model.
//! Ordinary inbox turns continue to honor a teammate's configured tier. Evidence goes to model_tiers.json.
use crate::support;
use crate::support::text_of;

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
const DEFAULT_MODEL: &str = "gpt-6.1-terra";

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
    } else if last_text.starts_with("call ") {
        let (tool, args) =
            crate::support::mock_provider::parse_call(&last_text).expect("call <tool> <args>");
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
        format!("---\nname: {name}\ndescription: probe agent\ntools: read\ninbox_enabled: {inbox}\n{extra}---\n\nYou are {name}.\n"),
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
            .merge(crate::support::responses_mock::routes(post(completions)))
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
        base_url: Some(format!("{mock_base}/v1")),
    }];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "tiers-mock".to_owned(),
        model: DEFAULT_MODEL.to_owned(),
    });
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
        ("scout", DEFAULT_MODEL),
        ("thinker", DEFAULT_MODEL),
        ("plain", DEFAULT_MODEL),
        ("pinned", DEFAULT_MODEL),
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
    api.post(
        "/api/agent-tools/inbox",
        json!({"args": {"action": "send", "to": "mailer", "content": "hello"}}),
    )
    .await;
    let inbox = mock.wait_for("inbox", before + 1).await[before].clone();
    assert_eq!(
        inbox["model"], DEFAULT_MODEL,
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
        ("scout", json!("fast"), DEFAULT_MODEL, "tier"),
        ("thinker", json!("deep"), DEFAULT_MODEL, "tier"),
        ("greedy", Value::Null, "gpt-6-astra", "pinned"),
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

#[tokio::test]
async fn queued_assignment_uses_the_originating_main_profile() {
    let home = tempfile::tempdir().expect("disposable home");
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("create home");
    std::fs::write(home.path().join("IDENTITY.md"), "Name: Probe").unwrap();
    std::fs::remove_file(home.path().join("BOOTSTRAP.md")).unwrap();
    write_agent(home.path(), "profile-worker", "", true);

    let (origin, origin_server) = support::tool_llm::serve_llm().await;
    let barrier = origin.pause_request_containing("originating Main turn");
    let origin_base = origin_server.base.clone();
    let default = Mock::default();
    let default_base = serve(
        Router::new()
            .merge(crate::support::responses_mock::routes(post(completions)))
            .with_state(default.clone()),
    )
    .await;
    let mut config = AppConfig::load_from_path(&home.path().join("config.toml")).unwrap();
    config.profiles = [("default", &default_base), ("origin", &origin_base)]
        .into_iter()
        .map(|(id, base)| ProviderProfile {
            id: id.into(),
            name: id.into(),
            provider_kind: Provider::OpenAI,
            auth_method: AuthMethod::ApiKey,
            base_url: Some(format!("{base}/v1")),
        })
        .collect();
    config.profiles.insert(
        0,
        ProviderProfile {
            id: "official".into(),
            name: "official".into(),
            provider_kind: Provider::OpenAI,
            auth_method: AuthMethod::ApiKey,
            base_url: None,
        },
    );
    config.chat_model_choice = None;
    config.knowledge_graph.enabled = false;
    config.dreaming.scheduled = false;
    let mut credentials = CredentialsConfig {
        api_secret: Some(SECRET.into()),
        ..Default::default()
    };
    for id in ["official", "default", "origin"] {
        credentials.profiles.insert(
            id.into(),
            ProfileSecrets {
                api_key: Some("test-key".into()),
                ..Default::default()
            },
        );
    }
    let (app, state) = support::build_test_app_with_state(home.path(), config, credentials).await;
    let api = Signed::new(serve(app).await, SECRET);
    let (status, run) = api.call(reqwest::Method::POST, "/api/runs", Some(json!({
        "message": "originating Main turn", "conversationId": "desktop", "profileId": "origin", "model": "gpt-6-astra"
    }))).await;
    assert!(status.is_success(), "{run}");
    let run_id = run["id"].as_str().expect("Main run id").to_owned();
    tokio::time::timeout(Duration::from_secs(30), barrier.wait_for_request())
        .await
        .expect("Main reaches provider");
    let token = support::caller_token(
        &state,
        rushdino_agent::caller::Caller {
            actor: "main".into(),
            conversation: Some("desktop".into()),
            run: Some(run_id),
            turn: rushdino_agent::caller::Turn::Main,
            ..Default::default()
        },
    );
    let marker = "origin profile assignment";
    let (status, assigned) = api
        .call_as(
            token.secret(),
            reqwest::Method::POST,
            "/api/agents/profile-worker/assign",
            json!({"message": marker, "modelTier": "balanced"}),
        )
        .await;
    assert!(status.is_success(), "{assigned}");
    barrier.release();
    let inbox = support::eventually(
        || async {
            origin
                .requests
                .lock()
                .unwrap()
                .iter()
                .find(|request| {
                    request["messages"].as_array().is_some_and(|messages| {
                        messages.iter().any(|item| text_of(item).contains(marker))
                    })
                })
                .cloned()
        },
        Option::is_some,
    )
    .await
    .expect("origin provider receives assignment");
    assert_eq!(inbox["model"], "gpt-6-astra");
    assert!(
        default.bodies("inbox").is_empty(),
        "assignment used default profile"
    );
    let trace = support::eventually(|| async {
        sqlx::query_as::<_, (Option<String>, Option<String>)>("SELECT provider, model FROM trace_spans WHERE name='inbox: profile-worker' AND input_excerpt=? AND status='ok'")
            .bind(marker).fetch_optional(state.pool().as_ref()).await.unwrap()
    }, Option::is_some).await.expect("completed assignment trace");
    assert_eq!(trace.1.as_deref(), Some("gpt-6-astra"));
    let profile: Option<String> =
        sqlx::query_scalar("SELECT assignment_profile_id FROM agent_messages WHERE id=?")
            .bind(assigned["assignmentId"].as_str().unwrap())
            .fetch_one(state.pool().as_ref())
            .await
            .unwrap();
    assert_eq!(profile.as_deref(), Some("origin"));
    support::server::write_artifact(
        "assignment_profile_routing.json",
        &json!({"model": inbox["model"], "trace": trace, "profile": profile}),
    );
}
