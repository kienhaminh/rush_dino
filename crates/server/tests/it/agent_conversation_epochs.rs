//! Agent conversations driven by cron and by the session tool keep an Epoch like operator
//! conversations. A mock OpenAI-compatible provider records every request; nested agent turns are
//! labelled by their conversation:
//! - a cron job run through the API, with a USER.md edit in between, retains its bound prompt until
//!   reset, then sends the edit under a new `epochId` and keeps that prompt stable;
//! - the same holds for a cron job run by the `cron_manage` tool and for a turn sent with
//!   `session_send`, and `pendingChanges` stays true until reset takes up the edit.
//!
//! Writes the timeline to `$CARGO_TARGET_TMPDIR/agent_conversation_epochs.json`.
//!
//! Failure modes this guards:
//! - tool-driven turns rebuild the system prompt from disk every turn;
//! - an edit is never applied to a reset tool-driven conversation;
//! - `pendingChanges` compares against the operator variant (with the agent index) and is always true
//!   for tool-driven conversations;
//! - a tool-driven turn reuses an Epoch bound by the operator variant.
//! - a tool-driven compaction drops old rows without storing its replacement summary.
use crate::support;
use crate::support::{signed, signed::serve};

use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{extract::State, routing::post, Json, Router};
use futures::{SinkExt, StreamExt};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, Message},
};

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
            default_model: "gpt-6-astra".to_owned(),
            base_url: Some(format!("{mock_base}/v1")),
        }];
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

    async fn operator_turn(&self, message: &str) {
        let ws_url = self.base.replacen("http://", "ws://", 1) + "/api/ws/chat";
        let mut request = ws_url.into_client_request().expect("websocket request");
        request.headers_mut().insert(
            "authorization",
            signed::authorization(SECRET, "GET", "/api/ws/chat", b"")
                .parse()
                .unwrap(),
        );
        let (mut socket, _) = connect_async(request).await.expect("connect websocket");
        socket
            .send(Message::Text(
                json!({"conversation_id": "desktop", "message": message}).to_string(),
            ))
            .await
            .expect("send chat");
        tokio::time::timeout(Duration::from_secs(20), async {
            while let Some(Ok(frame)) = socket.next().await {
                let Message::Text(text) = frame else { continue };
                let payload: Value = serde_json::from_str(&text).unwrap_or_default();
                match payload["type"].as_str() {
                    Some("assistant_message") => return,
                    Some("error") => panic!("chat {message:?} failed: {payload}"),
                    _ => {}
                }
            }
            panic!("socket closed before the reply");
        })
        .await
        .expect("reply within timeout");
        let _ = socket.close(None).await;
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
                &format!("/api/sessions/{conversation}"),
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
async fn session_compaction_keeps_summary_and_reply_after_restart() {
    let home = tempfile::tempdir().expect("temp home");
    let h = Harness::start_with_context(home.path(), Some(4_000)).await;
    let harness = &h;
    let turn = |input: String| async move {
        harness
            .operator_turn(&format!(
                "call session_send {}",
                json!({
                    "sessionId": "session-compaction", "message": input,
                })
            ))
            .await;
    };
    turn(format!(
        "ping:session-compaction\nSESSION_RETENTION_MARKER\nSESSION_RETENTION_TOOL_LOOP\n{}",
        "bulk ".repeat(2_200)
    ))
    .await;
    let first = h.epoch("session-compaction").await;
    let session_calls_before_edit = h
        .mock
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|(label, _)| label == "session-compaction")
        .count();
    let marker = h.edit_user_context().await;
    turn("ping:session-compaction".to_owned()).await;
    let compacted = h.epoch("session-compaction").await;
    assert_ne!(compacted["epochId"], first["epochId"]);
    assert_eq!(compacted["pendingChanges"], false);
    let durable = h
        .request(
            reqwest::Method::GET,
            "/api/sessions/session-compaction",
            None,
        )
        .await;
    let durable_messages = durable["messages"].as_array().unwrap();
    let middle_tool_call = durable_messages
        .iter()
        .find(|message| {
            message["role"] == "assistant"
                && message["tool_calls"].as_array().is_some_and(|calls| {
                    calls.iter().any(|call| {
                        call["name"] == "session_send"
                            && call["arguments"]["sessionId"] == "retention-helper-1"
                    })
                })
        })
        .expect("the compacted first tool call remains in the durable transcript");
    let middle_tool_result = durable_messages
        .iter()
        .find(|message| {
            message["role"] == "tool" && text_of(message).contains("SESSION_TOOL_RESULT_1")
        })
        .expect("the compacted first tool result remains in the durable transcript");
    let original_user = durable_messages
        .iter()
        .find(|message| text_of(message).contains("SESSION_RETENTION_MARKER"))
        .expect("the compacted opening user message remains in the durable transcript");
    let calls = h
        .mock
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|(label, _)| label == "session-compaction")
        .map(|(_, body)| body.clone())
        .collect::<Vec<_>>();
    assert!(session_calls_before_edit > 0 && calls.len() > session_calls_before_edit);
    assert_eq!(
        system_of(&calls[session_calls_before_edit - 1]),
        system_of(&calls[session_calls_before_edit]),
        "ordinary session turn refreshed its prompt after the USER.md edit"
    );

    let restarted = Harness::start(home.path()).await;
    restarted
        .operator_turn(&format!(
            "call session_send {}",
            json!({
                "sessionId": "session-compaction", "message": "ping:session-compaction",
            })
        ))
        .await;
    let next = restarted
        .mock
        .requests
        .lock()
        .unwrap()
        .iter()
        .find(|(label, _)| label == "session-compaction")
        .map(|(_, body)| body.clone())
        .expect("post-restart session request");
    assert!(system_of(&next).contains(&marker));
    assert!(
        next["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|message| text_of(message).contains("Earlier history: durable summary marker.")),
        "compaction summary was not durable: {next}"
    );
    let history = next["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| {
            !support::is_runtime_context(message)
                && message["role"] != "system"
                && message["role"] != "developer"
        })
        .collect::<Vec<_>>();
    let raw_original_leaked = history.iter().any(|message| {
        text_of(message).contains("SESSION_RETENTION_MARKER")
            || text_of(message).contains("bulk bulk")
    });
    assert!(
        !raw_original_leaked,
        "compacted transcript rows leaked back into the model context: {next}"
    );
    assert!(
        text_of(history[0]).starts_with("[Conversation history — compacted]"),
        "summary followed retained history: {next}"
    );
    assert_eq!(history[1]["role"], "assistant");
    assert!(text_of(history[1]).starts_with("Understood, I have the context"));
    assert!(
        next["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|message| message["role"] == "assistant" && text_of(message) == "pong"),
        "completion reply was not durable: {next}"
    );
    assert_eq!(
        restarted.epoch("session-compaction").await["epochId"],
        compacted["epochId"]
    );
    let artifact = json!({
        "replay": "cargo test -p rushdino-server --test it agent_conversation_epochs::session_compaction_keeps_summary_and_reply_after_restart",
        "epochBefore": first["epochId"], "epochAfterCompaction": compacted["epochId"],
        "retention": {
            "originalUserMessageId": original_user["id"],
            "middleToolCallMessageId": middle_tool_call["id"],
            "middleToolResultMessageId": middle_tool_result["id"],
            "rawOriginalLeakedAfterRestart": raw_original_leaked,
        },
        "requestAfterRestart": next,
    });
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("session_completion.json");
    std::fs::write(path, serde_json::to_string_pretty(&artifact).unwrap()).expect("write artifact");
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

    let tool_job = h.create_cron_job("cron-tool").await;
    let tool = takes_up_an_edit_after_reset(&h, "cron-tool", || async {
        h.operator_turn(&format!(
            "call cron_manage {}",
            json!({"action": "run_now", "jobId": tool_job})
        ))
        .await;
    })
    .await;

    let session = takes_up_an_edit_after_reset(&h, "session-probe", || async {
        h.operator_turn(&format!(
            "call session_send {}",
            json!({"sessionId": "session-probe", "message": "ping:session-probe"})
        ))
        .await;
    })
    .await;

    let artifact = json!({
        "apiCron": api,
        "toolCron": tool,
        "sessionSend": session,
    });
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("agent_conversation_epochs.json");
    std::fs::write(&path, serde_json::to_string_pretty(&artifact).unwrap())
        .expect("write artifact");
}
