//! Agent conversations driven by cron keep an Epoch like operator conversations. A mock OpenAI-compatible provider records every request; nested agent turns are
//! labelled by their conversation:
//! - a cron job run through the API, with a USER.md edit in between, retains its bound prompt until
//!   reset, then sends the edit under a new `epochId` and keeps that prompt stable, and
//!   `pendingChanges` stays true until reset takes up the edit.
//!
//! Writes the timeline to `$CARGO_TARGET_TMPDIR/agent_conversation_epochs.json`.
//!
//! Failure modes this guards:
//! - cron-driven turns rebuild the system prompt from disk every turn;
//! - an edit is never applied to a reset cron conversation;
//! - `pendingChanges` compares against the operator variant (with the agent index) and is always true
//!   for cron conversations.
use crate::support;
use crate::support::text_of;
use crate::support::{signed, signed::serve};

use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex},
};

use axum::{extract::State, routing::post, Json, Router};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};

const SECRET: &str = "agent-conversation-epochs-secret";
const USER_CONTEXT_MARKER: &str = "AGENT_EPOCH_USER_CONTEXT_MARKER";

#[derive(Clone, Default)]
struct Mock {
    requests: Arc<Mutex<Vec<(String, Value)>>>,
    retention_tool_calls: Arc<Mutex<HashMap<String, usize>>>,
}

impl Mock {
    fn systems(&self, label: &str) -> Vec<String> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(l, _)| l == label)
            .map(|(_, body)| system_of(body))
            .collect()
    }
}

fn system_of(body: &Value) -> String {
    text_of(&body["messages"][0])
}

/// Nested agent turns send `ping:<conversation>`; operator turns send
/// `call <tool> <json args>`.
async fn completions(State(mock): State<Mock>, Json(body): Json<Value>) -> String {
    const RETENTION_TRIGGER: &str = "SESSION_RETENTION_TOOL_LOOP";
    const RETENTION_DONE: &str = "SESSION_RETENTION_LOOP_DONE";

    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let last = messages.last().cloned().unwrap_or_default();
    let last_text = text_of(&last);
    let is_compaction =
        messages.len() == 1 && last_text.starts_with("Summarize the following conversation");
    let is_agent_session = messages.iter().any(|message| {
        message["role"] == "user"
            && (text_of(message).starts_with("ping:session-compaction")
                || (text_of(message).starts_with("[Conversation history — compacted]")
                    && text_of(message).contains(RETENTION_TRIGGER)))
    });
    let retention_done = messages
        .iter()
        .any(|message| text_of(message).contains(RETENTION_DONE));
    let (label, reply_body) = if is_compaction {
        let finished = mock
            .retention_tool_calls
            .lock()
            .unwrap()
            .get("session-compaction")
            .copied()
            .unwrap_or_default()
            >= 2;
        let summary = if last_text.contains(RETENTION_TRIGGER) {
            format!(
                "Earlier history: durable summary marker. {RETENTION_TRIGGER}{}",
                if finished {
                    format!(" {RETENTION_DONE}")
                } else {
                    String::new()
                }
            )
        } else {
            "Earlier history: durable summary marker.".to_owned()
        };
        ("summary".to_owned(), reply(&summary, None))
    } else if is_agent_session && !retention_done {
        let step = {
            let mut calls = mock.retention_tool_calls.lock().unwrap();
            let step = calls.entry("session-compaction".to_owned()).or_default();
            if *step < 2 {
                *step += 1;
                Some(*step)
            } else {
                None
            }
        };
        if let Some(step) = step {
            let args = json!({
                "sessionId": format!("retention-helper-{step}"),
                "message": format!("ping:retention-helper-{step}"),
            })
            .to_string();
            (
                "session-compaction".to_owned(),
                reply("", Some(("session_send", &args))),
            )
        } else {
            ("session-compaction".to_owned(), reply("pong", None))
        }
    } else if let Some(conversation) = last_text.strip_prefix("ping:") {
        let conversation = conversation.lines().next().unwrap().to_owned();
        let response = if let Some(step) = conversation.strip_prefix("retention-helper-") {
            format!(
                "SESSION_TOOL_RESULT_{step} {}",
                "large tool result ".repeat(2_000)
            )
        } else {
            "pong".to_owned()
        };
        (conversation, reply(&response, None))
    } else if last["role"] == "tool" {
        ("operator".to_owned(), reply("Done.", None))
    } else if last_text.starts_with("call ") {
        let (tool, args) =
            crate::support::mock_provider::parse_call(&last_text).expect("call <tool> <json args>");
        ("operator".to_owned(), reply("", Some((tool, args))))
    } else {
        ("operator".to_owned(), reply("Noted.", None))
    };
    mock.requests.lock().unwrap().push((label, body));
    reply_body
}

fn reply(content: &str, tool: Option<(&str, &str)>) -> String {
    let delta = match tool {
        None => json!({
            "id": "x", "object": "chat.completion.chunk",
            "choices": [{"index": 0, "delta": {"content": content}, "finish_reason": "stop"}],
        }),
        Some((name, arguments)) => json!({
            "id": "x", "object": "chat.completion.chunk",
            "choices": [{"index": 0, "delta": {"tool_calls": [{
                "index": 0, "id": format!("call_{}", uuid::Uuid::new_v4().simple()), "type": "function",
                "function": {"name": name, "arguments": arguments},
            }]}, "finish_reason": "tool_calls"}],
        }),
    };
    let usage = json!({
        "id": "x", "object": "chat.completion.chunk", "choices": [],
        "usage": {"prompt_tokens": 100, "completion_tokens": 10, "total_tokens": 110},
    });
    format!("data: {delta}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
}

struct Harness {
    base: String,
    client: reqwest::Client,
    mock: Mock,
    user_edits: Mutex<usize>,
}

impl Harness {
    async fn start(home: &Path) -> Self {
        Self::start_with_context(home, None).await
    }

    async fn start_with_context(home: &Path, max_context_tokens: Option<usize>) -> Self {
        let mock = Mock::default();
        let mock_base = serve(
            Router::new()
                .route("/v1/chat/completions", post(completions))
                .with_state(mock.clone()),
        )
        .await;
        rushdino_common::init::ensure_rushdino_dir_at(home).expect("create home");
        std::fs::write(home.join("IDENTITY.md"), "Name: Probe").expect("finish onboarding");
        if home.join("BOOTSTRAP.md").exists() {
            std::fs::remove_file(home.join("BOOTSTRAP.md")).expect("finish onboarding");
        }
        let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
        config.profiles = vec![ProviderProfile {
            id: "agent-epoch-mock".to_owned(),
            name: "agent-epoch-mock".to_owned(),
            provider_kind: Provider::OpenAI,
            auth_method: AuthMethod::ApiKey,
            base_url: Some(format!("{mock_base}/v1")),
        }];
        config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
            profile_id: "agent-epoch-mock".to_owned(),
            model: "gpt-6-astra".to_owned(),
        });
        config.security.hmac_auth_enabled = true;
        config.agent.max_context_tokens = max_context_tokens;
        let mut credentials = CredentialsConfig {
            api_secret: Some(SECRET.to_owned()),
            ..Default::default()
        };
        credentials.profiles.insert(
            "agent-epoch-mock".to_owned(),
            ProfileSecrets {
                api_key: Some("test-key".to_owned()),
                ..Default::default()
            },
        );
        let app = support::build_test_app(home, config, credentials).await;
        Self {
            base: serve(app).await,
            client: reqwest::Client::new(),
            mock,
            user_edits: Mutex::new(0),
        }
    }

    async fn request(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> Value {
        let bytes = body
            .map(|body| serde_json::to_vec(&body).expect("serialize body"))
            .unwrap_or_default();
        let response = self
            .client
            .request(method.clone(), format!("{}{path}", self.base))
            .header("content-type", "application/json")
            .header(
                "authorization",
                signed::authorization(SECRET, method.as_str(), path, &bytes),
            )
            .body(bytes)
            .send()
            .await
            .expect("request");
        let status = response.status();
        let body: Value = response.json().await.unwrap_or(Value::Null);
        assert!(status.is_success(), "{path}: {status} {body}");
        body
    }

    async fn edit_user_context(&self) -> String {
        let n = {
            let mut edits = self.user_edits.lock().unwrap();
            *edits += 1;
            *edits
        };
        self.request(
            reqwest::Method::PATCH,
            "/api/system/soul-memory/file",
            Some(json!({
                "filename": "USER.md",
                "content": format!("{USER_CONTEXT_MARKER}_{n}: prefer concise answers."),
            })),
        )
        .await;
        format!("{USER_CONTEXT_MARKER}_{n}")
    }

    async fn epoch(&self, conversation: &str) -> Value {
        let detail = self
            .request(
                reqwest::Method::GET,
                &format!("/api/sessions/{conversation}?pending=true"),
                None,
            )
            .await;
        json!({"epochId": detail["epochId"], "pendingChanges": detail["pendingChanges"]})
    }

    async fn reset(&self, conversation: &str) {
        self.request(
            reqwest::Method::POST,
            &format!("/api/sessions/{conversation}/reset"),
            Some(json!({})),
        )
        .await;
    }

    async fn create_cron_job(&self, conversation: &str) -> String {
        let job = self
            .request(
                reqwest::Method::POST,
                "/api/cron",
                Some(json!({
                    "name": format!("ping {conversation}"),
                    "schedule": {"kind": "at", "run_at": "2099-01-01T00:00:00Z"},
                    "target": {"kind": "agent_turn", "message": format!("ping:{conversation}"), "conversation_id": conversation},
                })),
            )
            .await;
        job["id"]
            .as_str()
            .or_else(|| job["job"]["id"].as_str())
            .unwrap_or_else(|| panic!("cron job id: {job}"))
            .to_owned()
    }
}

/// Runs `turn`, edits USER.md, confirms ordinary turns keep the old Epoch, then resets and verifies
/// that the next turn takes up the edit under a new Epoch.
async fn takes_up_an_edit_after_reset<F, Fut>(h: &Harness, conversation: &str, turn: F) -> Value
where
    F: Fn() -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    turn().await;
    let first = h.epoch(conversation).await;
    assert!(first["epochId"].is_string(), "{conversation}: {first}");
    assert_eq!(first["pendingChanges"], false, "{conversation}: {first}");

    let marker = h.edit_user_context().await;
    let pending = h.epoch(conversation).await;
    assert_eq!(pending["pendingChanges"], true, "{conversation}: {pending}");
    assert_eq!(pending["epochId"], first["epochId"], "{conversation}");

    turn().await;
    let still_bound = h.epoch(conversation).await;
    assert_eq!(
        still_bound["epochId"], first["epochId"],
        "{conversation}: {still_bound}"
    );
    assert_eq!(
        still_bound["pendingChanges"], true,
        "{conversation}: {still_bound}"
    );
    let systems = h.mock.systems(conversation);
    assert_eq!(
        systems.len(),
        2,
        "{conversation}: {} requests",
        systems.len()
    );
    assert_eq!(
        systems[0], systems[1],
        "{conversation}: ordinary turn refreshed prompt"
    );

    h.reset(conversation).await;
    turn().await;
    let second = h.epoch(conversation).await;
    assert_ne!(
        second["epochId"], first["epochId"],
        "{conversation}: {second}"
    );
    assert_eq!(second["pendingChanges"], false, "{conversation}: {second}");
    let systems = h.mock.systems(conversation);
    assert_eq!(
        systems.len(),
        3,
        "{conversation}: {} requests",
        systems.len()
    );
    assert!(
        systems[2].contains(&marker),
        "{conversation}: edit not applied"
    );
    assert!(
        !systems[0].contains(&marker) && !systems[1].contains(&marker),
        "{conversation}: edit leaked early"
    );

    turn().await;
    let third = h.epoch(conversation).await;
    assert_eq!(third["epochId"], second["epochId"], "{conversation}");
    let systems = h.mock.systems(conversation);
    assert_eq!(
        systems.len(),
        4,
        "{conversation}: {} requests",
        systems.len()
    );
    assert_eq!(
        systems[2], systems[3],
        "{conversation}: system prompt changed with no edit"
    );
    json!({"epochBeforeEdit": first["epochId"], "epochAfterReset": second["epochId"], "pendingBeforeReset": true, "systemPromptBytes": systems[3].len(), "marker": marker})
}

#[tokio::test]
async fn agent_conversations_take_up_edits_after_reset() {
    let home = tempfile::tempdir().expect("temp home");
    let h = Harness::start(home.path()).await;

    let api_job = h.create_cron_job("cron-api").await;
    let api = takes_up_an_edit_after_reset(&h, "cron-api", || async {
        h.request(
            reqwest::Method::POST,
            &format!("/api/cron/{api_job}/run"),
            None,
        )
        .await;
    })
    .await;

    let artifact = json!({
        "apiCron": api,
    });
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("agent_conversation_epochs.json");
    std::fs::write(&path, serde_json::to_string_pretty(&artifact).unwrap())
        .expect("write artifact");
}
