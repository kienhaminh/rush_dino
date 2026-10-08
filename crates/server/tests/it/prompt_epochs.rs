//! Epochs keep a conversation's prompt fixed until compaction or a reset/new context. Against a mock
//! OpenAI-compatible endpoint that records every request:
//! - a skill, USER.md and an agent definition edited mid-conversation stay pending across ordinary
//!   turns, while a fresh conversation takes them up;
//! - a turn after that, with nothing edited, sends a byte-identical system prompt and keeps `epochId`;
//! - prompt file edits survive an app restart, stay fixed through a successful compaction turn and
//!   any tool-loop calls in it, then appear in the next turn;
//! - a failed compaction leaves the existing epoch bound;
//! - an explicit reset clears the epoch and takes up all current prompt files;
//! - an agent's own USER.md edit remains pending until reset or successful compaction;
//! - a running Workflow keeps its Epoch: node B still gets the agent definition node A saw after the
//!   skill and agent file are edited mid-run, and the next Workflow run loads the edit.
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
//! - Workflow node prompts read the live agent file instead of the run's Epoch;
//! - compaction in the WebSocket path fails the turn while persisting it;
//! - the desktop path compacts again on every turn and rebinds its Epoch each time.
//! - a storage failure publishes a compacted cursor or refreshed Epoch without the reply.
use crate::support;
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
use tokio::sync::Notify;
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, Message},
};

const SECRET: &str = "prompt-epochs-operator-secret";
const SKILL_MARKER: &str = "EPOCH_SKILL_MARKER";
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

#[derive(Clone, Default)]
struct Mock {
    requests: Arc<Mutex<Vec<(String, Value)>>>,
    release_node_a: Arc<Notify>,
    fail_compaction: Arc<AtomicBool>,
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

fn text_of(message: &Value) -> String {
    match &message["content"] {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part["text"].as_str())
            .collect::<Vec<_>>()
            .join(""),
        _ => String::new(),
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

fn workflow_graph() -> Value {
    json!({
        "schemaVersion": 2,
        "objective": "Write a two-part note",
        "criteria": ["Part A is written", "Part B is written"],
        "maxConcurrency": 1,
        "nodes": [
            {"id": "a", "capability": "agent", "agentId": "software-engineer", "instructions": "Write part A.", "dependsOn": [], "inputs": [], "outputs": ["part-a"], "timeoutSeconds": 60, "maxAttempts": 1},
            {"id": "b", "capability": "agent", "agentId": "software-engineer", "instructions": "Write part B.", "dependsOn": ["a"], "inputs": ["part-a"], "outputs": ["part-b"], "timeoutSeconds": 60, "maxAttempts": 1}
        ]
    })
}

fn verification(user: &str) -> String {
    let request: Value = serde_json::from_str(user).expect("node request JSON");
    let outputs = request["inputs"]["outputs"].as_object().expect("outputs");
    let criteria: Vec<Value> = request["criteria"]
        .as_array()
        .expect("criteria")
        .iter()
        .map(|criterion| {
            let node = if criterion.as_str().unwrap_or_default().contains("Part A") {
                "a"
            } else {
                "b"
            };
            json!({
                "criterion": criterion,
                "passed": true,
                "evidence": [{"nodeId": node, "quote": outputs[node]}],
            })
        })
        .collect();
    json!({"passed": true, "criteria": criteria, "summary": "Both parts are written."}).to_string()
}

async fn mock_completions(State(mock): State<Mock>, Json(body): Json<Value>) -> Response {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let system = system_of(&body);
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
    } else if system.contains("isolated workflow node") {
        if last_user.contains("Evaluate every success criterion") {
            ("verify", verification(&last_user), None)
        } else if last_user.contains("Write part A.") {
            mock.requests
                .lock()
                .unwrap()
                .push(("node-a".into(), body.clone()));
            mock.release_node_a.notified().await;
            return reply("Part A: the opening.".into(), None).into_response();
        } else {
            ("node-b", "Part B: the closing.".to_owned(), None)
        }
    } else if last["role"] == "tool" {
        ("chat", "Workflow drafted.".to_owned(), None)
    } else if last_user.contains("draft workflow") {
        (
            "chat",
            String::new(),
            Some((
                "workflow",
                json!({"action": "create", "graph": workflow_graph()}),
            )),
        )
    } else if last_user.contains("remember my preference") {
        (
            "chat",
            String::new(),
            Some((
                "memory_write",
                json!({"file": "USER.md", "content": format!("{PREFERENCE_MARKER}: likes terse answers.")}),
            )),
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
    base: String,
    client: reqwest::Client,
    mock: Mock,
}

impl Harness {
    async fn start(home: &Path, max_context_tokens: Option<usize>) -> Self {
        let mock = Mock::default();
        let mock_base = serve(
            Router::new()
                .route("/v1/chat/completions", post(mock_completions))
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
            "epoch-mock".to_owned(),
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

    async fn edit_skill_and_memory(&self) {
        self.send(
            reqwest::Method::POST,
            "/api/skills",
            json!({
                "name": "epoch-probe",
                "description": format!("{SKILL_MARKER} probe skill"),
                "instructions": "Probe the epoch.",
            }),
        )
        .await;
        self.send(
            reqwest::Method::PATCH,
            "/api/system/soul-memory/file",
            json!({"filename": "USER.md", "content": format!("{MEMORY_MARKER}: prefers short answers.")}),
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

    async fn wait_for_workflow(&self, workflow: &str, state: &str) -> Value {
        for _ in 0..200 {
            let detail = self.get(&format!("/api/workflows/{workflow}")).await;
            if detail["state"] == state {
                return detail;
            }
            assert!(
                !matches!(
                    detail["state"].as_str(),
                    Some("failed" | "cancelled" | "unknown")
                ),
                "workflow ended early: {detail}"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("workflow {workflow} never reached {state}");
    }
}

fn has_new_content(system: &str) -> bool {
    system.contains(SKILL_MARKER) && system.contains(MEMORY_MARKER)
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
    let bound = before_restart.get("/api/conversations/desktop").await;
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
    let after_edit = before_restart.get("/api/conversations/desktop").await;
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
    let compacted = after_restart.get("/api/conversations/desktop").await;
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
    let refreshed = after_restart.get("/api/conversations/desktop").await;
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
    let before = h.get("/api/conversations/desktop").await;
    let epoch_one = before["epochId"].as_str().expect("epochId").to_owned();
    let system_one = h.last_chat_system();

    edit_prompt_files(home);
    h.mock.fail_compaction.store(true, Ordering::SeqCst);
    h.turn("desktop", "compaction attempt one").await;
    assert_eq!(h.last_chat_system(), system_one);
    h.turn("desktop", "compaction attempt two").await;
    assert_eq!(h.last_chat_system(), system_one);
    assert_eq!(h.mock.labelled("summary").len(), 2);
    let after = h.get("/api/conversations/desktop").await;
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
    let first = h.get("/api/conversations/desktop").await;
    let epoch_one = first["epochId"].as_str().expect("epochId").to_owned();
    assert_eq!(first["pendingChanges"], false, "{first}");
    let system_one = h.last_chat_system();
    h.edit_skill_and_memory().await;
    std::fs::write(
        home.join("agents").join("software-engineer.md"),
        format!("---\nname: software-engineer\ndescription: {AGENT_MARKER} edited agent\n---\n\nEdited.\n"),
    )
    .expect("edit agent definition");
    let pending = h.get("/api/conversations/desktop").await;
    assert_eq!(pending["epochId"], epoch_one.as_str(), "{pending}");
    assert_eq!(pending["pendingChanges"], true, "{pending}");
    assert_ne!(system_one.len(), 0);

    h.turn("desktop", "hello two").await;
    let system_two = h.last_chat_system();
    assert_eq!(
        system_two, system_one,
        "an ordinary turn changed the prompt"
    );
    let still_bound = h.get("/api/conversations/desktop").await;
    assert_eq!(still_bound["epochId"], epoch_one.as_str(), "{still_bound}");
    assert_eq!(still_bound["pendingChanges"], true, "{still_bound}");

    h.turn("desktop", "hello three").await;
    let system_three = h.last_chat_system();
    assert_eq!(
        system_one, system_three,
        "a later ordinary turn changed the prompt"
    );
    assert_eq!(
        h.get("/api/conversations/desktop").await["pendingChanges"],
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
    let fresh = h.get(&format!("/api/conversations/{fresh_id}")).await;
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
    let before = h.get("/api/conversations/desktop").await;
    let epoch_one = before["epochId"].as_str().expect("epochId").to_owned();
    let system_one = h.last_chat_system();

    h.edit_skill_and_memory().await;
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
    let compacted = h.get("/api/conversations/desktop").await;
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
    let settled = h.get("/api/conversations/desktop").await;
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
    let epoch_one = h.get("/api/conversations/desktop").await["epochId"]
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
    let after = h.get("/api/conversations/desktop").await;
    assert_eq!(after["epochId"], epoch_one.as_str(), "{after}");
    assert_eq!(after["pendingChanges"], true, "{after}");

    h.turn("desktop", "hello three").await;
    let system_three = h.last_chat_system();
    assert_eq!(
        system_one, system_three,
        "the agent's own edit changed the bound prefix before reset"
    );
    let waiting = h.get("/api/conversations/desktop").await;
    assert_eq!(waiting["epochId"], epoch_one.as_str(), "{waiting}");
    assert_eq!(waiting["pendingChanges"], true, "{waiting}");

    h.edit_skill_and_memory().await;
    let pending = h.get("/api/conversations/desktop").await;
    assert_eq!(pending["pendingChanges"], true, "{pending}");
    h.reset("desktop").await;
    h.turn("desktop", "hello four").await;
    assert!(
        has_new_content(&h.last_chat_system()),
        "a reset context did not load the latest memory edits"
    );
    let applied = h.get("/api/conversations/desktop").await;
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
    let epoch_one = h.get("/api/conversations/desktop").await["epochId"]
        .as_str()
        .expect("epochId")
        .to_owned();

    h.turn("desktop", "remember my preference").await;
    assert!(
        !h.mock.labelled("summary").is_empty(),
        "compaction never ran"
    );
    let after = h.get("/api/conversations/desktop").await;
    assert_ne!(after["epochId"], epoch_one.as_str(), "{after}");
    assert_eq!(after["pendingChanges"], false, "{after}");

    h.turn("desktop", "after compaction").await;
    assert!(
        h.last_chat_system().contains(PREFERENCE_MARKER),
        "the agent's edit waited past compaction"
    );
    let applied = h.get("/api/conversations/desktop").await;
    assert_ne!(applied["epochId"], epoch_one.as_str(), "{applied}");

    json!({
        "epochBeforeAgentEdit": epoch_one,
        "pendingAfterCompaction": after["pendingChanges"],
        "epochAfterNextTurn": applied["epochId"],
    })
}

async fn workflow_run_keeps_epoch(home: &Path) -> Value {
    let h = Harness::start(home, None).await;

    h.turn("desktop", "draft workflow").await;
    let workflows = h.get("/api/workflows").await;
    let workflow = workflows["items"][0]["workflowId"]
        .as_str()
        .expect("workflow id")
        .to_owned();
    h.send(
        reqwest::Method::POST,
        &format!("/api/workflows/{workflow}/commands"),
        json!({"action": "start", "commandId": "epoch-start", "expectedVersion": workflows["items"][0]["workflowVersion"]}),
    )
    .await;

    for _ in 0..200 {
        if !h.mock.labelled("node-a").is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let node_a = h.mock.labelled("node-a");
    assert_eq!(node_a.len(), 1, "node A never reached the provider");
    let running = h.get(&format!("/api/workflows/{workflow}")).await;
    let run_epoch = running["epochId"]
        .as_str()
        .expect("workflow epochId")
        .to_owned();

    h.edit_skill_and_memory().await;
    std::fs::write(
        home.join("agents").join("software-engineer.md"),
        format!("---\nname: software-engineer\ndescription: Edited agent\n---\n\n{AGENT_MARKER} replaced prompt.\n"),
    )
    .expect("edit agent definition");
    h.mock.release_node_a.notify_one();

    let completed = h.wait_for_workflow(&workflow, "completed").await;
    assert_eq!(completed["epochId"], run_epoch.as_str(), "{completed}");
    let node_b = h.mock.labelled("node-b");
    assert_eq!(node_b.len(), 1);
    let system_a = system_of(&node_a[0]);
    let system_b = system_of(&node_b[0]);
    assert!(system_a.contains("offline smoke-test agent"), "{system_a}");
    assert_eq!(system_a, system_b, "node B left the run's epoch");
    assert!(!system_b.contains(AGENT_MARKER));

    h.turn("desktop", "draft workflow").await;
    let workflows = h.get("/api/workflows").await;
    let second = workflows["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["workflowId"] != workflow.as_str())
        .expect("second workflow")
        .clone();
    let second_id = second["workflowId"].as_str().unwrap().to_owned();
    h.send(
        reqwest::Method::POST,
        &format!("/api/workflows/{second_id}/commands"),
        json!({"action": "start", "commandId": "epoch-start-2", "expectedVersion": second["workflowVersion"]}),
    )
    .await;
    for _ in 0..200 {
        if h.mock.labelled("node-a").len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let new_run_system = system_of(&h.mock.labelled("node-a")[1]);
    assert!(
        new_run_system.contains(AGENT_MARKER),
        "a new workflow run must load the edited agent"
    );
    let second_detail = h.get(&format!("/api/workflows/{second_id}")).await;
    assert_ne!(second_detail["epochId"], run_epoch.as_str());
    h.mock.release_node_a.notify_one();

    json!({
        "workflowId": workflow,
        "runEpoch": run_epoch,
        "completedEpoch": completed["epochId"],
        "nodeBSystemMatchesNodeA": true,
        "secondRunEpoch": second_detail["epochId"],
        "secondRunLoadsEditedAgent": true,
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
        let before = h.get("/api/conversations/desktop").await;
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
        let after = h.get("/api/conversations/desktop").await;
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
        let recovered = restarted.get("/api/conversations/desktop").await;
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
    let workflow_home = tempfile::tempdir().expect("temp home");
    let artifact = json!({
        "newContext": edits_wait_for_a_new_context(new_context_home.path()).await,
        "agentEditReset": agent_edit_waits_until_reset(warm_home.path()).await,
        "compaction": compaction_keeps_the_epoch(compaction_home.path()).await,
        "agentEditCompaction": compaction_applies_the_agents_edit(agent_compaction_home.path()).await,
        "restartCompaction": prompt_files_wait_for_compaction_after_restart(restart_compaction_home.path()).await,
        "failedCompaction": failed_compaction_does_not_refresh_prompt(failed_compaction_home.path()).await,
        "workflowRun": workflow_run_keeps_epoch(workflow_home.path()).await,
    });
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("prompt_epochs.json");
    std::fs::write(&path, serde_json::to_string_pretty(&artifact).unwrap())
        .expect("write artifact");
}

#[tokio::test]
async fn legacy_pm_routing_epoch_refreshes_without_resetting_chat_history() {
    use rushdino_agent::epoch::{EpochSnapshot, EpochStore, PromptVariant};
    let home = tempfile::tempdir().expect("disposable home");
    let h = Harness::start(home.path(), None).await;
    h.turn("desktop", "keep this conversation before routing upgrade")
        .await;
    let pool = Arc::new(
        rushdino_common::db::init_pool(&home.path().join("data.db"))
            .await
            .unwrap(),
    );
    let epochs = EpochStore::new(pool.clone());
    let current = epochs
        .conversation_binding("desktop")
        .await
        .unwrap()
        .unwrap();
    let mut legacy: EpochSnapshot = current.epoch.snapshot.clone();
    legacy.layers.l1_static = "Main coordinates Projects through their assigned PM agents. Use action=ensure_pm when the PM is missing or failed.".to_owned();
    let old = epochs
        .rebind_conversation("desktop", PromptVariant::Operator, legacy)
        .await
        .unwrap();
    let before = h.get("/api/conversations/desktop").await;
    h.turn("desktop", "ask the appropriate teammate after the upgrade")
        .await;
    let after = h.get("/api/conversations/desktop").await;
    assert_ne!(after["epochId"], old.id, "obsolete routing remained bound");
    let system = h.last_chat_system();
    assert!(!system.contains("assigned PM agents"), "{system}");
    assert!(system.contains("select existing teammates"), "{system}");
    assert!(system.contains("## Main response synthesis"), "{system}");
    let old_retained = epochs
        .conversation_binding("desktop")
        .await
        .unwrap()
        .unwrap();
    assert_ne!(old_retained.epoch.id, old.id);
    let historical: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM conversation_epoch_history WHERE conversation_id='desktop' AND epoch_id=?")
        .bind(&old.id).fetch_one(pool.as_ref()).await.unwrap();
    assert!(historical > 0, "historical routing snapshot was discarded");
    let messages: Vec<String> = sqlx::query_scalar("SELECT content FROM messages WHERE conversation_id='desktop' AND role='user' ORDER BY created_at,id")
        .fetch_all(pool.as_ref()).await.unwrap();
    assert!(messages
        .iter()
        .any(|text| text == "keep this conversation before routing upgrade"));
    h.turn("desktop", "ordinary following turn").await;
    let stable = h.get("/api/conversations/desktop").await;
    assert_eq!(
        stable["epochId"], after["epochId"],
        "upgrade repeated on every turn"
    );
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("project_routing_epoch_upgrade.json");
    std::fs::write(
        path,
        serde_json::to_string_pretty(&json!({
            "before":before,"after":after,"stable":stable,"preservedUserMessages":messages,
            "historicalEpochRetained":historical,
        }))
        .unwrap(),
    )
    .unwrap();
}
