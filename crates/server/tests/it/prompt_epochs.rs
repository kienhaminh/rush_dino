//! Epochs keep a conversation's prompt fixed until compaction or a reset/new context. Against a mock
//! OpenAI-compatible endpoint that records every request:
//! - USER.md and an agent definition edited mid-conversation stay pending across ordinary
//!   turns, while a fresh conversation takes them up;
//! - a turn after that, with nothing edited, sends a byte-identical system prompt and keeps `epochId`;
//! - prompt file edits survive an app restart, stay fixed through a successful compaction turn and
//!   any tool-loop calls in it, then appear in the next turn;
//! - a failed compaction leaves the existing epoch bound;
//! - an explicit reset clears the epoch and takes up all current prompt files;
//! - an agent's own USER.md edit remains pending until reset or successful compaction.
//!
//! Writes the timeline to `$CARGO_TARGET_TMPDIR/prompt_epochs.json`.
//!
//! Failure modes this guards:
//! - the system prompt is rebuilt from disk on every turn;
//! - the epoch id changes when nothing changed (a new binding with the same content);
//! - an edit is never applied, or needs a request nobody sends any more;
//! - an edit changes the prompt but not `epochId`, so metrics credit the wrong Epoch;
//! - an ordinary message or app restart refreshes a conversation's bound prompt;
//! - a failed compaction refreshes the prompt as if the history had been compacted;
//! - `pendingChanges` stays true after the turn that applied the edit, or compares another prompt variant;
//! - compaction in the WebSocket path fails the turn while persisting it;
//! - the desktop path compacts again on every turn and rebinds its Epoch each time.
//! - a storage failure publishes a compacted cursor or refreshed Epoch without the reply.
use crate::support;
use crate::support::text_of;
use crate::support::{signed, signed::serve};

use std::{
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use axum::{
    extract::State,
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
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

const SECRET: &str = "prompt-epochs-operator-secret";
const USER_CONTEXT_MARKER: &str = "EPOCH_USER_CONTEXT_MARKER";
const MEMORY_MARKER: &str = "EPOCH_MEMORY_MARKER";
const AGENT_MARKER: &str = "EPOCH_AGENT_MARKER";
const PREFERENCE_MARKER: &str = "EPOCH_PREFERENCE_MARKER";
const AGENTS_FILE_MARKER: &str = "EPOCH_AGENTS_FILE_MARKER";
const SOUL_FILE_MARKER: &str = "EPOCH_SOUL_FILE_MARKER";
const IDENTITY_FILE_MARKER: &str = "EPOCH_IDENTITY_FILE_MARKER";
const USER_FILE_MARKER: &str = "EPOCH_USER_FILE_MARKER";
const AGENTS_FILE_BASE: &str = "EPOCH_AGENTS_FILE_BASE";
const SOUL_FILE_BASE: &str = "EPOCH_SOUL_FILE_BASE";
const IDENTITY_FILE_BASE: &str = "EPOCH_IDENTITY_FILE_BASE";
const USER_FILE_BASE: &str = "EPOCH_USER_FILE_BASE";

type SummaryGate = Option<(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>)>;

#[derive(Clone, Default)]
struct Mock {
    requests: Arc<Mutex<Vec<(String, Value)>>>,
    fail_compaction: Arc<AtomicBool>,
    summary_gate: Arc<Mutex<SummaryGate>>,
}

impl Mock {
    fn labelled(&self, label: &str) -> Vec<Value> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(l, _)| l == label)
            .map(|(_, body)| body.clone())
            .collect()
    }
}

fn system_of(body: &Value) -> String {
    body["messages"]
        .as_array()
        .and_then(|messages| messages.first())
        .filter(|m| m["role"] == "system" || m["role"] == "developer")
        .map(text_of)
        .unwrap_or_default()
}

/// Role and text of each history message: everything but the system prompt
/// and the new user message, without cache markers.
fn history_of(body: &Value) -> Vec<Value> {
    let messages = body["messages"].as_array().expect("messages");
    let conversation_messages: Vec<_> = messages
        .iter()
        .filter(|message| !support::is_runtime_context(message))
        .collect();
    conversation_messages[1..conversation_messages.len() - 1]
        .iter()
        .map(|m| json!({"role": m["role"], "text": text_of(m), "toolCalls": m["tool_calls"]}))
        .collect()
}

/// Name of the tool the latest assistant message called.
fn last_tool_call(messages: &[Value]) -> String {
    messages
        .iter()
        .rev()
        .find(|m| m["role"] == "assistant")
        .and_then(|m| m["tool_calls"][0]["function"]["name"].as_str())
        .unwrap_or_default()
        .to_owned()
}

async fn mock_completions(State(mock): State<Mock>, Json(body): Json<Value>) -> Response {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let last = messages.last().cloned().unwrap_or_default();
    let last_user = messages
        .iter()
        .rev()
        .find(|m| m["role"] == "user")
        .map(text_of)
        .unwrap_or_default();

    let (label, content, tool) = if messages.len() == 1
        && last_user.starts_with("Summarize the following conversation")
    {
        let gate = mock.summary_gate.lock().unwrap().clone();
        if let Some((entered, release)) = gate {
            entered.notify_one();
            release.notified().await;
        }
        if mock.fail_compaction.load(Ordering::SeqCst) {
            mock.requests
                .lock()
                .unwrap()
                .push(("summary".to_owned(), body));
            let error = json!({"error": {"message": "fixture compaction failure"}});
            return format!("data: {error}\n\n").into_response();
        }
        (
            "summary",
            "Earlier: the user sent a long note.".to_owned(),
            None,
        )
    } else if last["role"] == "tool"
        && last_user.contains("remember my preference")
        && last_tool_call(&messages) == "read"
    {
        // `write` overwrites only a file this conversation has read.
        (
            "chat",
            String::new(),
            Some((
                "write",
                json!({"path": "USER.md", "content": format!("{PREFERENCE_MARKER}: likes terse answers.")}),
            )),
        )
    } else if last["role"] == "tool" {
        ("chat", "Done.".to_owned(), None)
    } else if last_user.contains("remember my preference") {
        (
            "chat",
            String::new(),
            Some(("read", json!({"path": "USER.md"}))),
        )
    } else if last["role"] == "user" && last_user == "read large file" {
        (
            "chat",
            String::new(),
            Some(("read", json!({"path": "memory/epoch-large.md"}))),
        )
    } else {
        ("chat", "Noted.".to_owned(), None)
    };
    mock.requests
        .lock()
        .unwrap()
        .push((label.to_owned(), body.clone()));
    reply(content, tool).into_response()
}

fn reply(content: String, tool: Option<(&str, Value)>) -> String {
    let delta = match tool {
        None => json!({
            "id": "x", "object": "chat.completion.chunk",
            "choices": [{"index": 0, "delta": {"content": content}, "finish_reason": "stop"}],
        }),
        Some((name, arguments)) => json!({
            "id": "x", "object": "chat.completion.chunk",
            "choices": [{"index": 0, "delta": {"tool_calls": [{
                "index": 0, "id": format!("call_{}", uuid::Uuid::new_v4().simple()), "type": "function",
                "function": {"name": name, "arguments": arguments.to_string()},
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
    state: rushdino_server::AppState,
    base: String,
    client: reqwest::Client,
    mock: Mock,
}

impl Harness {
    async fn start(home: &Path, max_context_tokens: Option<usize>) -> Self {
        let mock = Mock::default();
        let mock_base = serve(
            Router::new()
                .merge(crate::support::responses_mock::routes(post(
                    mock_completions,
                )))
                .with_state(mock.clone()),
        )
        .await;
        rushdino_common::init::ensure_rushdino_dir_at(home).expect("create home");
        let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
        config.profiles = vec![ProviderProfile {
            id: "epoch-mock".to_owned(),
            name: "epoch-mock".to_owned(),
            provider_kind: Provider::OpenAI,
            auth_method: AuthMethod::ApiKey,
            base_url: Some(format!("{mock_base}/v1")),
        }];
        config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
            profile_id: "epoch-mock".to_owned(),
            model: "gpt-6-astra".to_owned(),
        });
        config.agent.max_context_tokens = max_context_tokens;
        let mut credentials = CredentialsConfig {
            api_secret: Some(SECRET.to_owned()),
            ..Default::default()
        };
        credentials.profiles.insert(
            "epoch-mock".to_owned(),
            ProfileSecrets {
                api_key: Some("test-key".to_owned()),
                ..Default::default()
            },
        );
        let (app, state) = support::build_test_app_with_state(home, config, credentials).await;
        Self {
            state,
            base: serve(app).await,
            client: reqwest::Client::new(),
            mock,
        }
    }

    async fn turn(&self, conversation: &str, message: &str) {
        self.turn_result(conversation, message)
            .await
            .unwrap_or_else(|error| panic!("chat {message:?} failed: {error}"));
    }

    async fn turn_result(&self, conversation: &str, message: &str) -> Result<(), String> {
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
                json!({"conversation_id": conversation, "message": message}).to_string(),
            ))
            .await
            .expect("send chat");
        let result = tokio::time::timeout(Duration::from_secs(20), async {
            while let Some(Ok(frame)) = socket.next().await {
                let Message::Text(text) = frame else { continue };
                let payload: Value = serde_json::from_str(&text).unwrap_or_default();
                match payload["type"].as_str() {
                    Some("assistant_message") if payload.get("workflow_id").is_none() => {
                        return Ok(());
                    }
                    Some("error") => return Err(payload.to_string()),
                    _ => {}
                }
            }
            panic!("socket closed before the reply");
        })
        .await
        .expect("reply within timeout");
        let _ = socket.close(None).await;
        result
    }

    async fn get(&self, path: &str) -> Value {
        let url = format!("{}{path}", self.base);
        let response = self
            .client
            .get(&url)
            .header(
                "authorization",
                signed::authorization(SECRET, "GET", &signed::path_of(&url), b""),
            )
            .send()
            .await
            .expect("GET");
        let status = response.status();
        let body: Value = response.json().await.unwrap_or(Value::Null);
        assert!(status.is_success(), "GET {path}: {status} {body}");
        body
    }

    async fn send(&self, method: reqwest::Method, path: &str, body: Value) -> Value {
        let url = format!("{}{path}", self.base);
        let bytes = serde_json::to_vec(&body).expect("serialize body");
        let response = self
            .client
            .request(method.clone(), &url)
            .header("content-type", "application/json")
            .header(
                "authorization",
                signed::authorization(SECRET, method.as_str(), &signed::path_of(&url), &bytes),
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

    async fn edit_user_context(&self) {
        self.send(
            reqwest::Method::PATCH,
            "/api/system/soul-memory/file",
            json!({
                "filename": "USER.md",
                "content": format!(
                    "{USER_CONTEXT_MARKER}: give concise explanations.\n{MEMORY_MARKER}: prefer short answers."
                ),
            }),
        )
        .await;
    }

    async fn reset(&self, conversation: &str) {
        self.send(
            reqwest::Method::POST,
            &format!("/api/sessions/{conversation}/reset"),
            json!({}),
        )
        .await;
    }

    fn last_chat_system(&self) -> String {
        system_of(self.mock.labelled("chat").last().expect("a chat request"))
    }
}

fn has_new_content(system: &str) -> bool {
    system.contains(USER_CONTEXT_MARKER) && system.contains(MEMORY_MARKER)
}

fn prepare_prompt_files(home: &Path) {
    let _ = std::fs::remove_file(home.join("BOOTSTRAP.md"));
    std::fs::write(home.join("AGENTS.md"), AGENTS_FILE_BASE).expect("seed AGENTS.md");
    std::fs::write(home.join("SOUL.md"), SOUL_FILE_BASE).expect("seed SOUL.md");
    std::fs::write(home.join("IDENTITY.md"), IDENTITY_FILE_BASE).expect("seed IDENTITY.md");
    std::fs::write(home.join("USER.md"), USER_FILE_BASE).expect("seed USER.md");
}

fn edit_prompt_files(home: &Path) {
    std::fs::write(home.join("AGENTS.md"), AGENTS_FILE_MARKER).expect("edit AGENTS.md");
    std::fs::write(home.join("SOUL.md"), SOUL_FILE_MARKER).expect("edit SOUL.md");
    std::fs::write(home.join("IDENTITY.md"), IDENTITY_FILE_MARKER).expect("edit IDENTITY.md");
    std::fs::write(home.join("USER.md"), USER_FILE_MARKER).expect("edit USER.md");
}

fn has_edited_prompt_files(system: &str) -> bool {
    [
        AGENTS_FILE_MARKER,
        SOUL_FILE_MARKER,
        IDENTITY_FILE_MARKER,
        USER_FILE_MARKER,
    ]
    .iter()
    .all(|marker| system.contains(marker))
}

async fn prompt_files_wait_for_compaction_after_restart(home: &Path) -> Value {
    let before_restart = Harness::start(home, None).await;
    prepare_prompt_files(home);
    before_restart.turn("desktop", "hello before restart").await;
    let bound = before_restart
        .get("/api/conversations/desktop?pending=true")
        .await;
    let epoch_one = bound["epochId"].as_str().expect("epochId").to_owned();
    let system_one = before_restart.last_chat_system();
    assert!(
        [
            AGENTS_FILE_BASE,
            SOUL_FILE_BASE,
            IDENTITY_FILE_BASE,
            USER_FILE_BASE
        ]
        .iter()
        .all(|marker| system_one.contains(marker)),
        "initial prompt did not contain the seeded files: {system_one}"
    );

    edit_prompt_files(home);
    before_restart
        .turn("desktop", "still using the old prompt")
        .await;
    assert_eq!(before_restart.last_chat_system(), system_one);
    let after_edit = before_restart
        .get("/api/conversations/desktop?pending=true")
        .await;
    assert_eq!(after_edit["epochId"], epoch_one.as_str(), "{after_edit}");
    assert_eq!(after_edit["pendingChanges"], true, "{after_edit}");

    let after_restart = Harness::start(home, Some(4_000)).await;
    std::fs::create_dir_all(home.join("memory")).expect("create memory directory");
    std::fs::write(home.join("memory/epoch-large.md"), "bulk ".repeat(20_000))
        .expect("seed large file for read tool");
    after_restart.turn("desktop", "read large file").await;
    let loop_calls = after_restart.mock.labelled("chat");
    assert_eq!(
        loop_calls.len(),
        2,
        "read tool did not continue the model loop"
    );
    for call in &loop_calls {
        assert_eq!(
            system_of(call),
            system_one,
            "the tool loop changed its prompt"
        );
    }
    assert_eq!(after_restart.mock.labelled("summary").len(), 1);
    let compacted = after_restart
        .get("/api/conversations/desktop?pending=true")
        .await;
    let epoch_two = compacted["epochId"].as_str().expect("epochId").to_owned();
    assert_ne!(
        epoch_two, epoch_one,
        "successful compaction kept the old epoch"
    );
    assert_eq!(compacted["pendingChanges"], false, "{compacted}");

    after_restart
        .turn("desktop", "after successful compaction")
        .await;
    let refreshed_system = after_restart.last_chat_system();
    assert!(
        has_edited_prompt_files(&refreshed_system),
        "the next turn did not load all edited prompt files: {refreshed_system}"
    );
    let refreshed = after_restart
        .get("/api/conversations/desktop?pending=true")
        .await;
    assert_eq!(refreshed["epochId"], epoch_two.as_str(), "{refreshed}");
    assert_eq!(refreshed["pendingChanges"], false, "{refreshed}");

    json!({
        "epochBeforeEdit": epoch_one,
        "epochAfterCompaction": epoch_two,
        "restartKeptBoundPrompt": true,
        "toolLoopRequestsKeptBoundPrompt": loop_calls.len(),
        "nextTurnLoadedEditedFiles": true,
    })
}

async fn failed_compaction_does_not_refresh_prompt(home: &Path) -> Value {
    let h = Harness::start(home, Some(4_000)).await;
    prepare_prompt_files(home);
    h.turn("desktop", &format!("long note: {}", "lorem ".repeat(2_200)))
        .await;
    let before = h.get("/api/conversations/desktop?pending=true").await;
    let epoch_one = before["epochId"].as_str().expect("epochId").to_owned();
    let system_one = h.last_chat_system();

    edit_prompt_files(home);
    h.mock.fail_compaction.store(true, Ordering::SeqCst);
    h.turn("desktop", "compaction attempt one").await;
    assert_eq!(h.last_chat_system(), system_one);
    h.turn("desktop", "compaction attempt two").await;
    assert_eq!(h.last_chat_system(), system_one);
    assert_eq!(h.mock.labelled("summary").len(), 2);
    let after = h.get("/api/conversations/desktop?pending=true").await;
    assert_eq!(after["epochId"], epoch_one.as_str(), "{after}");
    assert_eq!(after["pendingChanges"], true, "{after}");

    json!({
        "epochBeforeFailedCompaction": epoch_one,
        "failedSummaryAttempts": h.mock.labelled("summary").len(),
        "oldPromptStayedBound": true,
        "pendingAfterFailure": after["pendingChanges"],
    })
}

async fn edits_wait_for_a_new_context(home: &Path) -> Value {
    let h = Harness::start(home, None).await;

    h.turn("desktop", "hello one").await;
    let first = h.get("/api/conversations/desktop?pending=true").await;
    let epoch_one = first["epochId"].as_str().expect("epochId").to_owned();
    assert_eq!(first["pendingChanges"], false, "{first}");
    let system_one = h.last_chat_system();
    h.edit_user_context().await;
    std::fs::write(
        home.join("agents").join("software-engineer.md"),
        format!("---\nname: software-engineer\ndescription: {AGENT_MARKER} edited agent\n---\n\nEdited.\n"),
    )
    .expect("edit agent definition");
    let pending = h.get("/api/conversations/desktop?pending=true").await;
    assert_eq!(pending["epochId"], epoch_one.as_str(), "{pending}");
    assert_eq!(pending["pendingChanges"], true, "{pending}");
    assert_ne!(system_one.len(), 0);

    h.turn("desktop", "hello two").await;
    let system_two = h.last_chat_system();
    assert_eq!(
        system_two, system_one,
        "an ordinary turn changed the prompt"
    );
    let still_bound = h.get("/api/conversations/desktop?pending=true").await;
    assert_eq!(still_bound["epochId"], epoch_one.as_str(), "{still_bound}");
    assert_eq!(still_bound["pendingChanges"], true, "{still_bound}");

    h.turn("desktop", "hello three").await;
    let system_three = h.last_chat_system();
    assert_eq!(
        system_one, system_three,
        "a later ordinary turn changed the prompt"
    );
    assert_eq!(
        h.get("/api/conversations/desktop?pending=true").await["pendingChanges"],
        true,
        "the edit stopped being pending without a new context"
    );

    let created = h
        .send(
            reqwest::Method::POST,
            "/api/conversations",
            json!({"source": "mobile", "title": "Fresh"}),
        )
        .await;
    let fresh_id = created["id"].as_str().expect("conversation id").to_owned();
    h.turn(&fresh_id, "hello fresh").await;
    let fresh_system = h.last_chat_system();
    assert!(has_new_content(&fresh_system) && fresh_system.contains(AGENT_MARKER));
    let fresh = h
        .get(&format!("/api/conversations/{fresh_id}?pending=true"))
        .await;
    assert_eq!(fresh["pendingChanges"], false, "{fresh}");
    assert_ne!(fresh["epochId"], epoch_one.as_str(), "{fresh}");

    json!({
        "epochBeforeEdits": epoch_one,
        "pendingAfterEdits": pending["pendingChanges"],
        "epochStillOldAcrossTurns": true,
        "newContentInNewConversation": true,
        "newConversationEpoch": fresh["epochId"],
    })
}

async fn compaction_keeps_the_epoch(home: &Path) -> Value {
    let h = Harness::start(home, Some(4_000)).await;

    h.turn("desktop", &format!("long note: {}", "lorem ".repeat(2_200)))
        .await;
    let before = h.get("/api/conversations/desktop?pending=true").await;
    let epoch_one = before["epochId"].as_str().expect("epochId").to_owned();
    let system_one = h.last_chat_system();

    h.edit_user_context().await;
    h.turn("desktop", "short follow-up").await;
    assert!(
        !h.mock.labelled("summary").is_empty(),
        "compaction never ran"
    );
    assert_eq!(
        h.last_chat_system(),
        system_one,
        "compaction changed the prompt in the turn that performed it"
    );
    let compacted = h.get("/api/conversations/desktop?pending=true").await;
    let epoch_two = compacted["epochId"].as_str().expect("epochId").to_owned();
    assert_ne!(epoch_two, epoch_one, "{compacted}");
    assert_eq!(compacted["pendingChanges"], false, "{compacted}");

    h.turn("desktop", "after compaction").await;
    assert!(
        has_new_content(&h.last_chat_system()),
        "the turn after successful compaction did not load the edits"
    );
    h.turn("desktop", "second after compaction").await;
    assert_eq!(
        h.mock.labelled("summary").len(),
        1,
        "compaction was not persisted"
    );
    let chats = h.mock.labelled("chat");
    let (third, fourth) = (
        history_of(&chats[chats.len() - 2]),
        history_of(&chats[chats.len() - 1]),
    );
    assert!(
        third.len() < fourth.len() && fourth[..third.len()] == third[..],
        "history prefix changed after compaction: {third:?} vs {fourth:?}"
    );
    assert!(
        third[0]["text"]
            .as_str()
            .is_some_and(|t| t.starts_with("[Conversation history")),
        "context does not start at the summary: {third:?}"
    );
    let settled = h.get("/api/conversations/desktop?pending=true").await;
    assert_eq!(settled["epochId"], epoch_two.as_str(), "{settled}");
    let transcript = settled["messages"].as_array().expect("messages");
    assert!(
        transcript.iter().any(|m| m["content"]
            .as_str()
            .is_some_and(|c| c.starts_with("long note"))),
        "transcript lost the compacted messages: {settled}"
    );

    json!({
        "epochBeforeCompaction": epoch_one,
        "epochAfterCompaction": epoch_two,
        "epochAfterTwoMoreTurns": settled["epochId"],
        "summaryCalls": h.mock.labelled("summary").len(),
        "newContentAfterCompaction": true,
        "stableHistoryPrefix": third,
        "transcriptMessages": transcript.len(),
    })
}

async fn agent_edit_waits_until_reset(home: &Path) -> Value {
    let h = Harness::start(home, None).await;

    h.turn("desktop", "hello one").await;
    let epoch_one = h.get("/api/conversations/desktop?pending=true").await["epochId"]
        .as_str()
        .expect("epochId")
        .to_owned();
    let system_one = h.last_chat_system();

    h.turn("desktop", "remember my preference").await;
    let written = std::fs::read_to_string(home.join("USER.md")).unwrap_or_default();
    assert!(
        written.contains(PREFERENCE_MARKER),
        "the agent never wrote USER.md: {written}"
    );
    let after = h.get("/api/conversations/desktop?pending=true").await;
    assert_eq!(after["epochId"], epoch_one.as_str(), "{after}");
    assert_eq!(after["pendingChanges"], true, "{after}");

    h.turn("desktop", "hello three").await;
    let system_three = h.last_chat_system();
    assert_eq!(
        system_one, system_three,
        "the agent's own edit changed the bound prefix before reset"
    );
    let waiting = h.get("/api/conversations/desktop?pending=true").await;
    assert_eq!(waiting["epochId"], epoch_one.as_str(), "{waiting}");
    assert_eq!(waiting["pendingChanges"], true, "{waiting}");

    h.edit_user_context().await;
    let pending = h.get("/api/conversations/desktop?pending=true").await;
    assert_eq!(pending["pendingChanges"], true, "{pending}");
    h.reset("desktop").await;
    h.turn("desktop", "hello four").await;
    assert!(
        has_new_content(&h.last_chat_system()),
        "a reset context did not load the latest memory edits"
    );
    let applied = h.get("/api/conversations/desktop?pending=true").await;
    assert_ne!(applied["epochId"], epoch_one.as_str(), "{applied}");
    assert_eq!(applied["pendingChanges"], false, "{applied}");

    json!({
        "epochBeforeAgentEdit": epoch_one,
        "epochBeforeReset": waiting["epochId"],
        "prefixStableBeforeReset": true,
        "pendingAfterAgentEdit": after["pendingChanges"],
        "pendingAfterUserEdit": pending["pendingChanges"],
        "epochAfterUserEdit": applied["epochId"],
    })
}

async fn compaction_applies_the_agents_edit(home: &Path) -> Value {
    let h = Harness::start(home, Some(4_000)).await;

    h.turn("desktop", &format!("long note: {}", "lorem ".repeat(2_200)))
        .await;
    let epoch_one = h.get("/api/conversations/desktop?pending=true").await["epochId"]
        .as_str()
        .expect("epochId")
        .to_owned();

    h.turn("desktop", "remember my preference").await;
    assert!(
        !h.mock.labelled("summary").is_empty(),
        "compaction never ran"
    );
    let after = h.get("/api/conversations/desktop?pending=true").await;
    assert_ne!(after["epochId"], epoch_one.as_str(), "{after}");
    assert_eq!(after["pendingChanges"], false, "{after}");

    h.turn("desktop", "after compaction").await;
    assert!(
        h.last_chat_system().contains(PREFERENCE_MARKER),
        "the agent's edit waited past compaction"
    );
    let applied = h.get("/api/conversations/desktop?pending=true").await;
    assert_ne!(applied["epochId"], epoch_one.as_str(), "{applied}");

    json!({
        "epochBeforeAgentEdit": epoch_one,
        "pendingAfterCompaction": after["pendingChanges"],
        "epochAfterNextTurn": applied["epochId"],
    })
}

#[tokio::test]
async fn completion_rolls_back_transcript_and_epoch_on_storage_failure() {
    let mut evidence = Vec::new();
    for (failure, trigger) in [
        (
            "reply",
            "CREATE TRIGGER completion_failure BEFORE INSERT ON messages \
             WHEN NEW.conversation_id = 'desktop' AND NEW.role = 'assistant' \
             BEGIN SELECT RAISE(ABORT, 'fixture reply storage failure'); END",
        ),
        (
            "epoch",
            "CREATE TRIGGER completion_failure BEFORE INSERT ON conversation_epoch_history \
             WHEN NEW.conversation_id = 'desktop' \
             BEGIN SELECT RAISE(ABORT, 'fixture epoch storage failure'); END",
        ),
    ] {
        let home = tempfile::tempdir().expect("temp home");
        let h = Harness::start(home.path(), Some(4_000)).await;
        prepare_prompt_files(home.path());
        h.turn("desktop", &format!("long note: {}", "lorem ".repeat(2_200)))
            .await;
        let before = h.get("/api/conversations/desktop?pending=true").await;
        let pool = rushdino_common::db::init_pool(&home.path().join("data.db"))
            .await
            .expect("open database");
        let before_messages: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM messages WHERE conversation_id='desktop'")
                .fetch_one(&pool)
                .await
                .unwrap();
        let before_context: (Option<String>, Option<String>) = sqlx::query_as(
            "SELECT context_start_id,context_summary FROM conversations WHERE id='desktop'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        edit_prompt_files(home.path());
        sqlx::query(trigger).execute(&pool).await.unwrap();

        let error = h
            .turn_result("desktop", "compact with storage failure")
            .await
            .expect_err("storage failure must fail the turn");
        assert!(error.contains("fixture"), "{failure}: {error}");
        assert_eq!(h.mock.labelled("summary").len(), 1, "{failure}");
        let after = h.get("/api/conversations/desktop?pending=true").await;
        assert_eq!(after["epochId"], before["epochId"], "{failure}: {after}");
        assert_eq!(after["pendingChanges"], true, "{failure}: {after}");
        let after_context: (Option<String>, Option<String>) = sqlx::query_as(
            "SELECT context_start_id,context_summary FROM conversations WHERE id='desktop'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(
            after_context, before_context,
            "{failure}: cursor advanced without completion"
        );
        let after_messages: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM messages WHERE conversation_id='desktop'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(
            after_messages,
            before_messages + 1,
            "{failure}: partial reply persisted"
        );
        sqlx::query("DROP TRIGGER completion_failure")
            .execute(&pool)
            .await
            .unwrap();

        let restarted = Harness::start(home.path(), Some(4_000)).await;
        restarted
            .turn("desktop", "retry after storage failure")
            .await;
        let recovered = restarted
            .get("/api/conversations/desktop?pending=true")
            .await;
        assert_ne!(recovered["epochId"], before["epochId"], "{failure}");
        restarted
            .turn("desktop", "after recovered completion")
            .await;
        assert!(
            has_edited_prompt_files(&restarted.last_chat_system()),
            "{failure}"
        );
        let replies: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM messages WHERE conversation_id='desktop' AND role='assistant' AND content='Noted.'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(replies, 3, "{failure}: durable replies after restart");
        evidence.push(json!({"failure":failure,"error":error,"epochBefore":before["epochId"],"epochAfterRecovery":recovered["epochId"],"durableReplies":replies}));
    }
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("conversation_completion.json");
    std::fs::write(&path, serde_json::to_string_pretty(&json!({
        "replay": "cargo test -p rushdino-server --test it prompt_epochs::completion_rolls_back_transcript_and_epoch_on_storage_failure",
        "failures": evidence,
    })).unwrap()).expect("write completion artifact");
}

#[tokio::test]
async fn prompt_epochs_hold_changes_until_compaction_or_reset() {
    let new_context_home = tempfile::tempdir().expect("temp home");
    let warm_home = tempfile::tempdir().expect("temp home");
    let compaction_home = tempfile::tempdir().expect("temp home");
    let agent_compaction_home = tempfile::tempdir().expect("temp home");
    let restart_compaction_home = tempfile::tempdir().expect("temp home");
    let failed_compaction_home = tempfile::tempdir().expect("temp home");
    let artifact = json!({
        "newContext": edits_wait_for_a_new_context(new_context_home.path()).await,
        "agentEditReset": agent_edit_waits_until_reset(warm_home.path()).await,
        "compaction": compaction_keeps_the_epoch(compaction_home.path()).await,
        "agentEditCompaction": compaction_applies_the_agents_edit(agent_compaction_home.path()).await,
        "restartCompaction": prompt_files_wait_for_compaction_after_restart(restart_compaction_home.path()).await,
        "failedCompaction": failed_compaction_does_not_refresh_prompt(failed_compaction_home.path()).await,
    });
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("prompt_epochs.json");
    std::fs::write(&path, serde_json::to_string_pretty(&artifact).unwrap())
        .expect("write artifact");
}

#[tokio::test]
async fn idle_telegram_compaction_preserves_history_and_consumes_only_fresh_metrics() {
    let home = tempfile::tempdir().unwrap();
    let h = Harness::start(home.path(), Some(1000)).await;
    let engine = h.state.engine().unwrap();
    let conversation = engine
        .create_owned_conversation("local", "telegram", "Idle Telegram")
        .await
        .unwrap();
    let id = &conversation.id;
    let settings = rushdino_common::config::AutoCompactionConfig {
        enabled: true,
        idle_minutes: 60,
        context_threshold_percent: 60,
    };
    h.send(
        reqwest::Method::PATCH,
        "/api/config",
        json!({"auto_compaction":settings}),
    )
    .await;
    let pool = h.state.pool();
    sqlx::query("UPDATE conversations SET context_model='openai/gpt-6.1-terra' WHERE id=?")
        .bind(id)
        .execute(pool.as_ref())
        .await
        .unwrap();
    let old = (chrono::Utc::now() - chrono::Duration::hours(2)).to_rfc3339();
    for i in 0..8 {
        sqlx::query(
            "INSERT INTO messages(id,conversation_id,role,content,created_at) VALUES (?,?,?,?,?)",
        )
        .bind(format!("idle-{i}"))
        .bind(id)
        .bind(if i % 2 == 0 { "user" } else { "assistant" })
        .bind(format!("Message {i} {}", "history ".repeat(300)))
        .bind(&old)
        .execute(pool.as_ref())
        .await
        .unwrap();
    }
    assert!(
        !compact_idle(&engine, id, &settings).await.unwrap(),
        "unmeasured sessions must wait"
    );
    sqlx::query("INSERT INTO usage_metrics(id,conversation_id,provider,model,auth_method,prompt_tokens,completion_tokens,total_tokens,context_tokens,created_at) VALUES ('idle-usage',?,'openai','gpt-6.1-terra','apikey',600,0,600,600,?)")
        .bind(id).bind(&old).execute(pool.as_ref()).await.unwrap();
    assert!(
        !compact_idle(&engine, id, &settings).await.unwrap(),
        "exactly 60% must wait"
    );
    sqlx::query("UPDATE usage_metrics SET context_tokens=601 WHERE id='idle-usage'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    let invalid_body = serde_json::to_vec(&json!({"auto_compaction":{"idle_minutes":0}})).unwrap();
    let invalid = h
        .client
        .patch(format!("{}/api/config", h.base))
        .header("content-type", "application/json")
        .header(
            "authorization",
            signed::authorization(SECRET, "PATCH", "/api/config", &invalid_body),
        )
        .body(invalid_body)
        .send()
        .await
        .unwrap();
    assert_eq!(invalid.status(), reqwest::StatusCode::BAD_REQUEST);
    assert_eq!(
        AppConfig::load_from_path(&home.path().join("config.toml"))
            .unwrap()
            .auto_compaction,
        settings,
        "invalid settings must not be saved"
    );
    for patch in [
        json!({"enabled":false,"idle_minutes":60,"context_threshold_percent":60}),
        json!({"enabled":true,"idle_minutes":180,"context_threshold_percent":60}),
        json!({"enabled":true,"idle_minutes":60,"context_threshold_percent":70}),
    ] {
        h.send(
            reqwest::Method::PATCH,
            "/api/config",
            json!({"auto_compaction":patch}),
        )
        .await;
        let saved = AppConfig::load_from_path(&home.path().join("config.toml")).unwrap();
        assert_eq!(serde_json::to_value(&saved.auto_compaction).unwrap(), patch);
        assert!(
            !compact_idle(&engine, id, &saved.auto_compaction)
                .await
                .unwrap(),
            "saved mode, idle duration and threshold must govern compaction"
        );
    }
    h.send(
        reqwest::Method::PATCH,
        "/api/config",
        json!({"auto_compaction":settings}),
    )
    .await;
    sqlx::query("UPDATE usage_metrics SET model='different-model' WHERE id='idle-usage'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    assert!(
        !compact_idle(&engine, id, &settings).await.unwrap(),
        "a different model's occupancy is not current context"
    );
    sqlx::query("UPDATE usage_metrics SET model='gpt-6.1-terra' WHERE id='idle-usage'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    sqlx::query("UPDATE messages SET created_at=? WHERE id='idle-7'")
        .bind((chrono::Utc::now() - chrono::Duration::seconds(3599)).to_rfc3339())
        .execute(pool.as_ref())
        .await
        .unwrap();
    assert!(
        !compact_idle(&engine, id, &settings).await.unwrap(),
        "59 minutes 59 seconds of inactivity must wait"
    );
    sqlx::query("UPDATE messages SET created_at=? WHERE id='idle-7'")
        .bind(&old)
        .execute(pool.as_ref())
        .await
        .unwrap();
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,conversation_id,title,provider,model,created_at,updated_at) VALUES ('idle-run','assistant','queued',?,'Waiting','openai','gpt-6.1-terra',?,?)")
        .bind(id).bind(&old).bind(&old).execute(pool.as_ref()).await.unwrap();
    for state in [
        "queued",
        "running",
        "awaiting_input",
        "awaiting_approval",
        "blocked",
    ] {
        sqlx::query("UPDATE runtime_runs SET state=? WHERE id='idle-run'")
            .bind(state)
            .execute(pool.as_ref())
            .await
            .unwrap();
        assert!(
            matches!(
                compact_idle(&engine, id, &settings).await,
                Err(rushdino_common::AppError::Conflict(_))
            ),
            "{state} must block maintenance"
        );
    }
    sqlx::query("DELETE FROM runtime_runs WHERE id='idle-run'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    sqlx::query("INSERT INTO telegram_chat_bindings(bot_id,chat_id,user_id,conversation_id,created_at) VALUES (1,2,3,?,?)").bind(id).bind(&old).execute(pool.as_ref()).await.unwrap();
    sqlx::query("INSERT INTO telegram_updates(bot_id,update_id,chat_id,state,created_at,updated_at) VALUES (1,1,2,'received',?,?)").bind(&old).bind(&old).execute(pool.as_ref()).await.unwrap();
    assert!(
        !compact_idle(&engine, id, &settings).await.unwrap(),
        "receipt before run admission must block maintenance"
    );
    sqlx::query("DELETE FROM telegram_updates WHERE bot_id=1")
        .execute(pool.as_ref())
        .await
        .unwrap();
    std::fs::write(
        home.path().join("IDENTITY.md"),
        "An onboarded test assistant",
    )
    .unwrap();
    let bootstrap_before = std::fs::read(home.path().join("BOOTSTRAP.md")).unwrap();
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    *h.mock.summary_gate.lock().unwrap() = Some((entered.clone(), release.clone()));
    let pending_settings = settings.clone();
    let pending_engine = engine.clone();
    let pending_id = id.clone();
    let pending =
        tokio::spawn(
            async move { compact_idle(&pending_engine, &pending_id, &pending_settings).await },
        );
    tokio::time::timeout(Duration::from_secs(10), entered.notified())
        .await
        .unwrap();
    sqlx::query("INSERT INTO telegram_updates(bot_id,update_id,chat_id,state,created_at,updated_at) VALUES (1,2,2,'received',?,?)").bind(chrono::Utc::now().to_rfc3339()).bind(chrono::Utc::now().to_rfc3339()).execute(pool.as_ref()).await.unwrap();
    release.notify_one();
    assert!(
        !pending.await.unwrap().unwrap(),
        "a receipt arriving during summary must prevent publishing it"
    );
    assert_eq!(
        std::fs::read(home.path().join("BOOTSTRAP.md")).unwrap(),
        bootstrap_before,
        "rejected compaction must not retire onboarding files"
    );
    *h.mock.summary_gate.lock().unwrap() = None;
    sqlx::query("DELETE FROM telegram_updates WHERE bot_id=1")
        .execute(pool.as_ref())
        .await
        .unwrap();
    h.mock.fail_compaction.store(true, Ordering::SeqCst);
    assert!(compact_idle(&engine, id, &settings).await.is_err());
    let unchanged: Option<String> =
        sqlx::query_scalar("SELECT context_compacted_at FROM conversations WHERE id=?")
            .bind(id)
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    assert!(unchanged.is_none());
    h.mock.fail_compaction.store(false, Ordering::SeqCst);
    sqlx::query("UPDATE messages SET created_at=? WHERE id='idle-7'")
        .bind((chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339())
        .execute(pool.as_ref())
        .await
        .unwrap();
    assert!(
        compact_idle(&engine, id, &settings).await.unwrap(),
        "one hour idle and 60.1% occupancy must compact"
    );
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM messages WHERE conversation_id=?")
        .bind(id)
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    assert_eq!(count, 8, "compaction must preserve the stored transcript");
    let summary: String =
        sqlx::query_scalar("SELECT context_summary FROM conversations WHERE id=?")
            .bind(id)
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    assert!(!summary.is_empty());
    assert!(
        !compact_idle(&engine, id, &settings).await.unwrap(),
        "stale measurement must not trigger again"
    );
    sqlx::query("UPDATE conversations SET context_compacted_at=NULL WHERE id=?")
        .bind(id)
        .execute(pool.as_ref())
        .await
        .unwrap();
    engine.reset_session(id).await.unwrap();
    for i in 0..8 {
        sqlx::query(
            "INSERT INTO messages(id,conversation_id,role,content,created_at) VALUES (?,?,?,?,?)",
        )
        .bind(format!("after-reset-{i}"))
        .bind(id)
        .bind(if i % 2 == 0 { "user" } else { "assistant" })
        .bind("Observed history without new model usage ".repeat(100))
        .bind(&old)
        .execute(pool.as_ref())
        .await
        .unwrap();
    }
    assert!(
        !compact_idle(&engine, id, &settings).await.unwrap(),
        "a reset consumes pre-reset occupancy"
    );
    let reset_context: Option<String> =
        sqlx::query_scalar("SELECT context_summary FROM conversations WHERE id=?")
            .bind(id)
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    assert!(reset_context.is_none());
    std::fs::write(std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("idle_telegram_compaction.json"), serde_json::to_vec_pretty(&json!({"historyMessages":count,"summarySaved":true,"staleMetricsSkipped":true,"failedCompactionPreservedContext":true})).unwrap()).unwrap();
}

async fn compact_idle(
    engine: &rushdino_agent::AgentEngine,
    id: &str,
    settings: &rushdino_common::config::AutoCompactionConfig,
) -> rushdino_common::Result<bool> {
    let choice = engine.background_overrides("").await;
    engine
        .compact_idle_conversation(
            id,
            choice.provider.as_ref().unwrap(),
            choice.model.as_deref().unwrap(),
            settings,
        )
        .await
}

#[tokio::test]
async fn idle_compaction_applies_to_main_and_preserves_agent_owned_epochs() {
    let home = tempfile::tempdir().unwrap();
    let h = Harness::start(home.path(), Some(1000)).await;
    h.turn("desktop", "bind the operator epoch").await;
    for _ in 0..100 {
        let finished: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM trace_spans WHERE conversation_id='desktop' AND parent_span_id IS NULL AND status='ok')").fetch_one(h.state.pool().as_ref()).await.unwrap();
        if finished {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let engine = h.state.engine().unwrap();
    let pool = h.state.pool();
    let old = (chrono::Utc::now() - chrono::Duration::minutes(46)).to_rfc3339();
    let mut evidence = Vec::new();
    for (id, kind, source, variant, purpose, model) in [
        (
            "desktop",
            "user",
            "desktop",
            "operator",
            "chat",
            "gpt-6.1-terra",
        ),
        (
            "telegram-global-idle",
            "user",
            "telegram",
            "operator",
            "chat",
            "gpt-6.1-terra",
        ),
        (
            "project-main-global-idle",
            "agent",
            "agent",
            "operator",
            "inbox",
            "gpt-6.1-terra",
        ),
        (
            "teammate-global-idle",
            "agent",
            "agent",
            "agent_turn",
            "agent_turn",
            "idle-alt-model",
        ),
        (
            "cron-global-idle",
            "agent",
            "agent",
            "operator",
            "cron",
            "gpt-6.1-terra",
        ),
        (
            "inbox-global-idle",
            "agent",
            "agent",
            "agent_turn",
            "agent_turn",
            "gpt-6.1-terra",
        ),
        (
            "workflow-session-global-idle",
            "agent",
            "workflow_session",
            "agent_turn",
            "workflow_node",
            "gpt-6.1-terra",
        ),
    ] {
        if id != "desktop" {
            sqlx::query("INSERT INTO conversations(id,title,kind,source,owner_id,created_at,updated_at) VALUES (?,? ,?,?,'local',?,?)")
                .bind(id).bind(id).bind(kind).bind(source).bind(&old).bind(&old).execute(pool.as_ref()).await.unwrap();
            let epochs = rushdino_agent::epoch::EpochStore::new(pool.clone());
            let mut snapshot = epochs
                .conversation_binding("desktop")
                .await
                .unwrap()
                .unwrap()
                .epoch
                .snapshot;
            snapshot
                .layers
                .l1_static
                .push_str(&format!("\nOwner-specific prompt for {id}"));
            if purpose == "inbox" {
                sqlx::query("INSERT INTO projects(id,name,path,created_at,updated_at) VALUES ('global-idle-project','Scoped Project',?,?,?)").bind(home.path().to_string_lossy().as_ref()).bind(&old).bind(&old).execute(pool.as_ref()).await.unwrap();
                sqlx::query("UPDATE conversations SET project_id='global-idle-project' WHERE id=?")
                    .bind(id)
                    .execute(pool.as_ref())
                    .await
                    .unwrap();
                snapshot.layers.project_context =
                    "Project-owned instructions and approved Specs".to_owned();
            }
            let owner = if variant == "agent_turn" {
                rushdino_agent::epoch::PromptVariant::AgentTurn
            } else {
                rushdino_agent::epoch::PromptVariant::Operator
            };
            epochs
                .rebind_conversation(id, owner, snapshot)
                .await
                .unwrap();
        }
        sqlx::query("UPDATE conversations SET context_model=? WHERE id=?")
            .bind(if id == "cron-global-idle" {
                model.to_owned()
            } else {
                format!("openai/{model}")
            })
            .bind(id)
            .execute(pool.as_ref())
            .await
            .unwrap();
        let reusable = source != "workflow_session" && !id.starts_with("inbox-");
        let epoch: String =
            sqlx::query_scalar("SELECT epoch_id FROM conversation_epochs WHERE conversation_id=?")
                .bind(id)
                .fetch_one(pool.as_ref())
                .await
                .unwrap();
        sqlx::query("DELETE FROM messages WHERE conversation_id=?")
            .bind(id)
            .execute(pool.as_ref())
            .await
            .unwrap();
        sqlx::query("DELETE FROM usage_metrics WHERE conversation_id=?")
            .bind(id)
            .execute(pool.as_ref())
            .await
            .unwrap();
        sqlx::query("DELETE FROM runtime_runs WHERE conversation_id=?")
            .bind(id)
            .execute(pool.as_ref())
            .await
            .unwrap();
        sqlx::query("DELETE FROM trace_spans WHERE conversation_id=?")
            .bind(id)
            .execute(pool.as_ref())
            .await
            .unwrap();
        for i in 0..8 {
            sqlx::query("INSERT INTO messages(id,conversation_id,role,content,created_at) VALUES (?,?,?,?,?)")
                .bind(format!("{id}-{i}")).bind(id).bind(if i%2==0 {"user"} else {"assistant"}).bind("History ".repeat(300)).bind(&old).execute(pool.as_ref()).await.unwrap();
        }
        // Project/agent owners can have primary trace measurements without usage rollups.
        sqlx::query("INSERT INTO trace_spans(span_id,trace_id,kind,name,status,conversation_id,provider,model,prompt_tokens,completion_tokens,attributes_json,started_at,ended_at,created_at) VALUES (?,?,'llm_call','chat','ok',?,'openai',?,10,0,?, ?,?,?)")
            .bind(format!("measure-{id}")).bind(format!("trace-{id}")).bind(id).bind(model).bind(json!({"purpose":purpose}).to_string()).bind(&old).bind(&old).bind(&old).execute(pool.as_ref()).await.unwrap();
        if id == "desktop" {
            sqlx::query("INSERT INTO trace_spans(span_id,trace_id,kind,name,status,conversation_id,started_at,created_at) VALUES ('orphan-main','orphan-main','request','request','running','desktop',?,?)").bind(&old).bind(&old).execute(pool.as_ref()).await.unwrap();
        }
        let settings = Default::default();
        let app_config = AppConfig::load_from_path(&home.path().join("config.toml")).unwrap();
        let provider = rushdino_providers::ProviderService::from_config(
            &rushdino_providers::types::ProviderConfig::OpenAI {
                auth: rushdino_providers::types::OpenAIAuth::ApiKey {
                    api_key: "test-key".to_owned(),
                },
                model: model.to_owned(),
                base_url: app_config.profiles[0].base_url.clone(),
            },
        )
        .unwrap();
        if reusable {
            sqlx::query("UPDATE messages SET created_at=? WHERE id=?")
                .bind((chrono::Utc::now() - chrono::Duration::minutes(44)).to_rfc3339())
                .bind(format!("{id}-7"))
                .execute(pool.as_ref())
                .await
                .unwrap();
            assert!(
                engine
                    .idle_compaction_candidate(id, &settings)
                    .await
                    .unwrap()
                    .is_none(),
                "44 minutes must wait for {id}"
            );
            sqlx::query("UPDATE messages SET created_at=? WHERE id=?")
                .bind(&old)
                .bind(format!("{id}-7"))
                .execute(pool.as_ref())
                .await
                .unwrap();
        }
        let candidate = engine
            .idle_compaction_candidate(id, &settings)
            .await
            .unwrap();
        assert_eq!(candidate.is_some(), reusable, "candidate scope for {id}");
        if let Some(candidate) = candidate {
            assert_eq!(candidate.model, model);
        }
        if purpose == "inbox" {
            sqlx::query("INSERT INTO agent_messages(id,from_agent,to_agent,content,state,created_at,queue_key) VALUES ('global-pending','main','main','Queued','pending',?,?)").bind(&old).bind(id).execute(pool.as_ref()).await.unwrap();
            assert!(!engine
                .compact_idle_conversation(id, &provider, model, &settings)
                .await
                .unwrap());
            sqlx::query("DELETE FROM agent_messages WHERE id='global-pending'")
                .execute(pool.as_ref())
                .await
                .unwrap();
        }
        let compacted = engine
            .compact_idle_conversation(id, &provider, model, &settings)
            .await
            .unwrap();
        assert_eq!(compacted, reusable, "global idle policy for {id}");
        if reusable {
            let context = rushdino_agent::conversation::ConversationManager::new(pool.clone())
                .context_messages(id, &format!("openai/{model}"))
                .await
                .unwrap();
            assert!(
                context.len() < 8,
                "the next owner must consume the compacted context"
            );
            assert!(
                rushdino_agent::compaction::summary_of(&context[0]).is_some(),
                "the summary must reach the next owner"
            );
        }
        let count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM messages WHERE conversation_id=?")
                .bind(id)
                .fetch_one(pool.as_ref())
                .await
                .unwrap();
        assert_eq!(count, 8);
        if kind == "agent" {
            let after: (String, String) = sqlx::query_as(
                "SELECT epoch_id,variant FROM conversation_epochs WHERE conversation_id=?",
            )
            .bind(id)
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
            assert_eq!(
                after,
                (epoch, variant.to_owned()),
                "owner/frozen Epoch must not become an Operator prompt"
            );
        }
        if reusable {
            assert!(
                !engine
                    .compact_idle_conversation(id, &provider, model, &settings)
                    .await
                    .unwrap(),
                "stale measurements must be consumed for {id}"
            );
        } else {
            let summary: Option<String> =
                sqlx::query_scalar("SELECT context_summary FROM conversations WHERE id=?")
                    .bind(id)
                    .fetch_one(pool.as_ref())
                    .await
                    .unwrap();
            assert!(
                summary.is_none(),
                "single-use execution evidence must not be rewritten"
            );
        }
        evidence.push(
            json!({"session":id,"historyMessages":count,"ownerEpochPreserved":kind=="agent","compacted":compacted}),
        );
    }
    std::fs::write(
        Path::new(env!("CARGO_TARGET_TMPDIR")).join("global_idle_compaction.json"),
        serde_json::to_vec_pretty(&evidence).unwrap(),
    )
    .unwrap();
}

#[tokio::test]
async fn compaction_settings_apply_to_runtime_and_reject_invalid_ratios() {
    let home = tempfile::tempdir().unwrap();
    let h = Harness::start(home.path(), Some(1000)).await;
    let idle_before = h.get("/api/config").await["auto_compaction"].clone();
    h.send(
        reqwest::Method::PATCH,
        "/api/config",
        json!({"compaction":{"threshold":0.9,"keep_recent":0.25}}),
    )
    .await;
    let config = h.state.engine().unwrap().config().clone();
    assert_eq!(
        config.compaction.threshold, 0.9,
        "saved threshold must reach the live engine"
    );
    assert_eq!(
        config.compaction.keep_recent, 0.25,
        "saved retention must reach the live engine"
    );
    for ratios in [
        json!({"threshold":0.0,"keep_recent":0.25}),
        json!({"threshold":1.0,"keep_recent":0.25}),
        json!({"threshold":0.85,"keep_recent":0.0}),
        json!({"threshold":0.85,"keep_recent":0.85}),
        json!({"threshold":0.85,"keep_recent":0.9}),
        json!({"threshold":0.99,"keep_recent":0.96}),
    ] {
        let body = serde_json::to_vec(&json!({"compaction":ratios})).unwrap();
        let response = h
            .client
            .patch(format!("{}/api/config", h.base))
            .header("content-type", "application/json")
            .header(
                "authorization",
                signed::authorization(SECRET, "PATCH", "/api/config", &body),
            )
            .body(body)
            .send()
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            reqwest::StatusCode::BAD_REQUEST,
            "{ratios}"
        );
        let saved = AppConfig::load_from_path(&home.path().join("config.toml")).unwrap();
        assert_eq!(saved.compaction.threshold, 0.9);
        assert_eq!(saved.compaction.keep_recent, 0.25);
        assert_eq!(
            h.state.engine().unwrap().config().compaction,
            saved.compaction
        );
    }
    h.send(
        reqwest::Method::PATCH,
        "/api/config",
        json!({"compaction":{"threshold":0.85,"keep_recent":0.4}}),
    )
    .await;
    let saved = h.get("/api/config").await;
    assert_eq!(
        saved["auto_compaction"], idle_before,
        "running policy must not overwrite idle policy"
    );
    assert_eq!(
        h.state.engine().unwrap().config().compaction.threshold,
        0.85
    );
    assert_eq!(
        h.state.engine().unwrap().config().compaction.keep_recent,
        0.4
    );
}
