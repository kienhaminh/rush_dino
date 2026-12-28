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
const INBOX_INTRO: &str = "You received an inter-bot inbox message.";
const DEFAULT_MODEL: &str = "gpt-6.3-astra";
/// A direct operator message reaches the bot as the plain message, without the inbox intro.
const DIRECT_MESSAGE: &str = "direct message: hello";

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
    let last = messages
        .iter()
        .rev()
        // A previous worker's acknowledgement can arrive after the next command.
        // The scripted provider should still act on that command.
        .find(|message| {
            !support::is_runtime_context(message)
                && !text_of(message).starts_with("[Live update from @")
        })
        .cloned()
        .unwrap_or_default();
    let last_text = text_of(&last);
    let last_text = support::tool_llm::strip_sent_header(&last_text);
    let (label, reply_body) = if last["role"] == "tool" {
        ("operator", reply("Done.", None))
    } else if (last_text.starts_with(INBOX_INTRO) && last_text.contains("task:1"))
        || last_text.lines().next() == Some(DIRECT_MESSAGE)
    {
        ("inbox", reply("ack", None))
    } else if last_text.starts_with("call ") {
        let (tool, args) =
            crate::support::mock_provider::parse_call(last_text).expect("call <tool> <args>");
        ("operator", reply("", Some((tool, args))))
    } else {
        ("operator", reply("Noted.", None))
    };
    mock.requests.lock().unwrap().push((label.to_owned(), body));
    reply_body
}

async fn seed_tier_agent(
    home: &Path,
    name: &str,
    model_tier: Option<&str>,
    profile_id: Option<&str>,
    model: Option<&str>,
    inbox: bool,
) {
    let mut tpl = crate::support::bot_template(name, "probe agent", &format!("You are {name}."));
    tpl.inbox_enabled = inbox;
    tpl.model_tier = model_tier.map(str::to_owned);
    tpl.profile_id = profile_id.map(str::to_owned);
    tpl.model = model.map(str::to_owned);
    crate::support::seed_bot_at_home(home, tpl).await;
}

#[tokio::test]
async fn an_agents_tier_decides_the_model_of_its_turns() {
    let home = tempfile::tempdir().expect("disposable home");
    let home = home.path();
    let mock = Mock::default();
    let mock_base = serve(
        Router::new()
            .merge(crate::support::responses_mock::routes_with_models(
                post(completions),
                &["gpt-6.2-sol", DEFAULT_MODEL, "gpt-6.2-astra"],
            ))
            .with_state(mock.clone()),
    )
    .await;
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("create home");
    seed_tier_agent(home, "scout", Some("fast"), None, None, true).await;
    seed_tier_agent(home, "thinker", Some("deep"), None, None, true).await;
    seed_tier_agent(home, "plain", None, None, None, true).await;
    seed_tier_agent(home, "pinned", Some("fast"), None, Some("gpt-4.1"), true).await;
    seed_tier_agent(
        home,
        "pinned-profile",
        None,
        Some("tiers-mock"),
        Some("gpt-4.1"),
        true,
    )
    .await;
    seed_tier_agent(home, "greedy", None, None, Some("gpt-6.2-astra"), true).await;
    seed_tier_agent(home, "typo", Some("medium"), None, None, true).await;
    seed_tier_agent(home, "mailer", Some("fast"), None, None, true).await;

    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    config.profiles = vec![ProviderProfile {
        id: "tiers-mock".to_owned(),
        name: "tiers-mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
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
            access_token: Some("test-key".to_owned()),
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
        ("pinned-profile", "gpt-4.1"),
        ("greedy", DEFAULT_MODEL),
        ("typo", DEFAULT_MODEL),
    ] {
        let before = mock.bodies("inbox").len();
        api.turn(
            "desktop",
            &format!(
                "call message_bot {}",
                json!({"to": agent, "content": "task:1"})
            ),
        )
        .await;
        let body = mock.wait_for("inbox", before + 1).await[before].clone();
        assert_eq!(body["model"], expected, "inbox turn for {agent}");
        evidence.insert(format!("message_agent:{agent}"), body["model"].clone());
    }

    let before = mock.bodies("inbox").len();
    api.post(
        "/api/bots/mailer/messages",
        json!({"message": DIRECT_MESSAGE}),
    )
    .await;
    let inbox = mock.wait_for("inbox", before + 1).await[before].clone();
    assert_eq!(
        inbox["model"], DEFAULT_MODEL,
        "the direct chat honours the configured tier"
    );
    evidence.insert("direct:mailer".into(), inbox["model"].clone());

    let before = mock.bodies("inbox").len();
    let receipt = api
        .post(
            "/api/bots/pinned-profile/messages",
            json!({"message": DIRECT_MESSAGE}),
        )
        .await;
    let inbox_pinned = mock.wait_for("inbox", before + 1).await[before].clone();
    assert_eq!(
        inbox_pinned["model"], "gpt-4.1",
        "a worker pinned with both profile_id and model keeps its model on /messages"
    );
    let pool = crate::support::server::open_db(home).await;
    // Direct receipts now identify an assistant run, not a delegated inbox assignment.
    let (profile, model, conversation): (String, String, String) = sqlx::query_as(
        "SELECT fallback_profile_id, model, conversation_id FROM runtime_runs WHERE id = ?",
    )
    .bind(receipt["messageId"].as_str().expect("direct run id"))
    .fetch_one(&pool)
    .await
    .expect("persisted direct run");
    assert_eq!(profile, "tiers-mock");
    assert_eq!(model, "gpt-4.1");
    assert_eq!(conversation, receipt["conversationId"]);
    let pinned_id: String = sqlx::query_scalar("SELECT id FROM bots WHERE slug = 'pinned-profile'")
        .fetch_one(&pool)
        .await
        .expect("pinned-profile id");
    let trace_model = crate::support::server::wait_until("pinned-profile trace span", || async {
        sqlx::query_scalar::<_, Option<String>>(
            "SELECT model FROM trace_spans WHERE name = 'request' AND agent_id = ? AND conversation_id = ? AND status = 'ok' ORDER BY started_at DESC LIMIT 1",
        )
        .bind(&pinned_id)
        .bind(&conversation)
        .fetch_optional(&pool)
        .await
        .expect("trace query")
        .flatten()
    })
    .await;
    assert_eq!(trace_model, "gpt-4.1");
    pool.close().await;

    let listed = api.get("/api/bots").await;
    let item = |id: &str| {
        listed["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["slug"] == id)
            .cloned()
            .unwrap_or_else(|| panic!("{id} listed"))
    };
    for (agent, tier, resolved, source) in [
        ("scout", json!("fast"), DEFAULT_MODEL, "tier"),
        ("thinker", json!("deep"), DEFAULT_MODEL, "tier"),
        ("greedy", Value::Null, "gpt-6.2-astra", "pinned"),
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
async fn queued_message_uses_the_originating_main_profile() {
    let home = tempfile::tempdir().expect("disposable home");
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("create home");
    seed_tier_agent(home.path(), "profile-worker", None, None, None, true).await;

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
            auth_method: AuthMethod::OAuth,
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
    config.dreaming.scheduled = false;
    let mut credentials = CredentialsConfig {
        api_secret: Some(SECRET.into()),
        ..Default::default()
    };
    for id in ["official", "default", "origin"] {
        credentials.profiles.insert(
            id.into(),
            ProfileSecrets {
                access_token: Some("test-key".into()),
                ..Default::default()
            },
        );
    }
    let (app, state) = support::build_test_app_with_state(home.path(), config, credentials).await;
    let api = Signed::new(serve(app).await, SECRET);
    let (status, run) = api.call(reqwest::Method::POST, "/api/runs", Some(json!({
        "message": "originating Main turn", "conversationId": "desktop", "profileId": "origin", "model": "gpt-6.2-astra"
    }))).await;
    assert!(status.is_success(), "{run}");
    let run_id = run["id"].as_str().expect("Main run id").to_owned();
    tokio::time::timeout(Duration::from_secs(30), barrier.wait_for_request())
        .await
        .expect("Main reaches provider");
    let marker = "origin profile assignment";
    let engine = state.engine().expect("engine");
    let main_id = api.get("/api/bots/main").await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let worker_id = api.get("/api/bots/profile-worker").await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let ctx = rushdino_agent::runtime_context::ToolExecutionContext {
        actor_id: main_id,
        conversation_id: Some("desktop".into()),
        run_id: Some(run_id),
        ..Default::default()
    };
    let sent = engine
        .tool_registry()
        .get("message_bot")
        .unwrap()
        .execute_with_context(&ctx, json!({"to":worker_id,"content":marker}))
        .await
        .expect("send peer message");
    let sent: serde_json::Value = serde_json::from_str(&sent).unwrap();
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
    assert_eq!(inbox["model"], "gpt-6.2-astra");
    assert!(
        default.bodies("inbox").is_empty(),
        "assignment used default profile"
    );
    let trace = support::eventually(|| async {
        sqlx::query_as::<_, (Option<String>, Option<String>)>("SELECT provider, model FROM trace_spans WHERE name='inbox: profile-worker' AND agent_id=? AND input_excerpt=? AND status='ok'")
            .bind(&worker_id)
            .bind(marker).fetch_optional(state.pool().as_ref()).await.unwrap()
    }, Option::is_some).await.expect("completed assignment trace");
    assert_eq!(trace.1.as_deref(), Some("gpt-6.2-astra"));
    let profile: Option<String> =
        sqlx::query_scalar("SELECT assignment_profile_id FROM bot_messages WHERE id=?")
            .bind(sent["message_id"].as_str().unwrap())
            .fetch_one(state.pool().as_ref())
            .await
            .unwrap();
    assert_eq!(profile.as_deref(), Some("origin"));
    support::server::write_artifact(
        "assignment_profile_routing.json",
        &json!({"model": inbox["model"], "trace": trace, "profile": profile}),
    );
}
