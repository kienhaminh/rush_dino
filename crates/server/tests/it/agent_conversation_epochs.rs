//! Agent conversations driven by cron and by the session tool keep an Epoch
//! like operator conversations. A mock OpenAI-compatible provider records
//! every request; nested agent turns are labelled by their conversation:
//! - a cron job run twice through the API, with a skill edit in between,
//!   sends a byte-identical system prompt and keeps `epochId`;
//! - the same holds for a cron job run by the `cron_manage` tool and for a
//!   turn sent with `session_send`, and `pendingChanges` is false until the edit;
//! - once the scheduled `[prompt] epoch_window` passes, the next turn sends the edit.
//! Writes the timeline to `$CARGO_TARGET_TMPDIR/agent_conversation_epochs.json`.
//!
//! Failure modes this guards:
//! - tool-driven turns rebuild the system prompt from disk every turn;
//! - `pendingChanges` compares against the operator variant (with the agent
//!   index) and is always true for tool-driven conversations;
//! - a tool-driven turn reuses an Epoch bound by the operator variant;
//! - the window never rebinds tool-driven conversations.
use crate::support;

use std::{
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
use rushdino_security::auth_hmac::{canonical_message, compute_hmac};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, Message},
};

const SECRET: &str = "agent-conversation-epochs-secret";
const SKILL_MARKER: &str = "AGENT_EPOCH_SKILL_MARKER";

#[derive(Clone, Default)]
struct Mock {
    requests: Arc<Mutex<Vec<(String, Value)>>>,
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
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let last = messages.last().cloned().unwrap_or_default();
    let last_text = text_of(&last);
    let (label, reply_body) = if last["role"] == "tool" {
        ("operator".to_owned(), reply("Done.", None))
    } else if let Some(conversation) = last_text.strip_prefix("ping:") {
        (conversation.to_owned(), reply("pong", None))
    } else if let Some(call) = last_text.strip_prefix("call ") {
        let (tool, args) = call.split_once(' ').expect("call <tool> <args>");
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

async fn serve(app: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
    format!("http://{addr}")
}

fn authorization(method: &str, path: &str, body: &[u8]) -> String {
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock after epoch")
        .as_secs();
    let nonce = uuid::Uuid::new_v4().to_string();
    let signature = compute_hmac(
        SECRET.as_bytes(),
        &canonical_message(timestamp, &nonce, method, path, body),
    );
    format!("HMAC-SHA256 {timestamp}.{nonce}.{signature}")
}

struct Harness {
    base: String,
    client: reqwest::Client,
    mock: Mock,
    skill_edits: Mutex<usize>,
}

impl Harness {
    async fn start(home: &Path, epoch_window: Option<String>) -> Self {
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
        let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
        config.profiles = vec![ProviderProfile {
            id: "agent-epoch-mock".to_owned(),
            name: "agent-epoch-mock".to_owned(),
            provider_kind: Provider::OpenAI,
            auth_method: AuthMethod::ApiKey,
            default_model: "gpt-6-astra".to_owned(),
            base_url: Some(format!("{mock_base}/v1")),
        }];
        config.default_profile_id = Some("agent-epoch-mock".to_owned());
        config.security.hmac_auth_enabled = true;
        if let Some(window) = epoch_window {
            config.prompt.epoch_window = window;
        }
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
            skill_edits: Mutex::new(0),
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
                authorization(method.as_str(), path, &bytes),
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
            authorization("GET", "/api/ws/chat", b"").parse().unwrap(),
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

    async fn edit_skill(&self) -> String {
        let n = {
            let mut edits = self.skill_edits.lock().unwrap();
            *edits += 1;
            *edits
        };
        self.request(
            reqwest::Method::POST,
            "/api/skills",
            Some(json!({
                "name": format!("agent-epoch-probe-{n}"),
                "description": format!("{SKILL_MARKER}_{n}"),
                "instructions": "Probe the epoch.",
            })),
        )
        .await;
        format!("{SKILL_MARKER}_{n}")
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

/// Runs `turn` twice with a skill edit in between and checks the
/// conversation kept its Epoch and sent the same system prompt.
async fn keeps_epoch_across_edit<F, Fut>(h: &Harness, conversation: &str, turn: F) -> Value
where
    F: Fn() -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    turn().await;
    let first = h.epoch(conversation).await;
    assert!(first["epochId"].is_string(), "{conversation}: {first}");
    assert_eq!(first["pendingChanges"], false, "{conversation}: {first}");

    let marker = h.edit_skill().await;
    let pending = h.epoch(conversation).await;
    assert_eq!(pending["pendingChanges"], true, "{conversation}: {pending}");

    turn().await;
    let second = h.epoch(conversation).await;
    assert_eq!(second["epochId"], first["epochId"], "{conversation}");
    let systems = h.mock.systems(conversation);
    assert_eq!(
        systems.len(),
        2,
        "{conversation}: {} requests",
        systems.len()
    );
    assert_eq!(
        systems[0], systems[1],
        "{conversation}: system prompt changed"
    );
    assert!(!systems[1].contains(&marker), "{conversation}: edit leaked");
    json!({"epochId": first["epochId"], "pendingAfterEdit": true, "systemPromptBytes": systems[0].len(), "marker": marker})
}

#[tokio::test]
async fn agent_conversations_keep_epochs_until_a_boundary() {
    let home = tempfile::tempdir().expect("temp home");
    let h = Harness::start(home.path(), None).await;

    let api_job = h.create_cron_job("cron-api").await;
    let api = keeps_epoch_across_edit(&h, "cron-api", || async {
        h.request(
            reqwest::Method::POST,
            &format!("/api/cron/{api_job}/run"),
            None,
        )
        .await;
    })
    .await;

    let tool_job = h.create_cron_job("cron-tool").await;
    let tool = keeps_epoch_across_edit(&h, "cron-tool", || async {
        h.operator_turn(&format!(
            "call cron_manage {}",
            json!({"action": "run_now", "jobId": tool_job})
        ))
        .await;
    })
    .await;

    let session = keeps_epoch_across_edit(&h, "session-probe", || async {
        h.operator_turn(&format!(
            "call session_send {}",
            json!({"sessionId": "session-probe", "message": "ping:session-probe"})
        ))
        .await;
    })
    .await;

    let window_home = tempfile::tempdir().expect("temp home");
    let window_at = chrono::Local::now() + chrono::Duration::seconds(6);
    let w = Harness::start(
        window_home.path(),
        Some(window_at.format("%H:%M:%S").to_string()),
    )
    .await;
    let send = || async {
        w.operator_turn(&format!(
            "call session_send {}",
            json!({"sessionId": "window-probe", "message": "ping:window-probe"})
        ))
        .await;
    };
    let before = keeps_epoch_across_edit(&w, "window-probe", send).await;
    let wait = (window_at - chrono::Local::now())
        .to_std()
        .unwrap_or_default();
    tokio::time::sleep(wait + Duration::from_secs(1)).await;
    send().await;
    let after = w.epoch("window-probe").await;
    assert_ne!(after["epochId"], before["epochId"], "window did not rebind");
    let systems = w.mock.systems("window-probe");
    assert!(
        systems
            .last()
            .unwrap()
            .contains(before["marker"].as_str().unwrap()),
        "window did not apply the skill edit"
    );

    let artifact = json!({
        "apiCron": api,
        "toolCron": tool,
        "sessionSend": session,
        "window": {
            "at": window_at.format("%H:%M:%S").to_string(),
            "before": before,
            "after": after,
            "editApplied": true,
        },
    });
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("agent_conversation_epochs.json");
    std::fs::write(&path, serde_json::to_string_pretty(&artifact).unwrap())
        .expect("write artifact");
}
