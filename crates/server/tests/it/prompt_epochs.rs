//! Epochs keep the prompt prefix fixed within a turn and between turns that changed nothing, and take
//! up a change at the next turn without anyone applying it. Against a mock OpenAI-compatible endpoint
//! that records every request:
//! - a skill, USER.md and an agent definition edited mid-conversation set `pendingChanges`, leave the
//!   epoch as it was until the next message, and are in that message's system prompt, with a new `epochId`;
//! - a turn after that, with nothing edited, sends a byte-identical system prompt and keeps `epochId`;
//! - what the conversation's own agent wrote to `USER.md` waits while the provider still caches the
//!   prompt: `epochId` and the system prompt stay as they were, a user's edit made after it applies
//!   with both, and once the cache is cold or the history was compacted the next message takes it up;
//! - compaction does not rebind by itself: later turns start at the stored summary, make no summary
//!   call, keep `epochId`, and the transcript keeps every message;
//! - a running Plan keeps its Epoch: node B still gets the agent definition node A saw after the
//!   skill and agent file are edited mid-run, and the next Plan run loads the edit.
//!
//! Writes the timeline to `$CARGO_TARGET_TMPDIR/prompt_epochs.json`.
//!
//! Failure modes this guards:
//! - the system prompt is rebuilt from disk on every turn;
//! - the epoch id changes when nothing changed (a new binding with the same content);
//! - an edit is never applied, or needs a request nobody sends any more;
//! - an edit changes the prompt but not `epochId`, so metrics credit the wrong Epoch;
//! - the agent's own `USER.md` write rebinds its conversation while the cache is warm, never applies
//!   after it, or hides a user's edit made after it;
//! - `pendingChanges` stays true after the turn that applied the edit, or compares another prompt variant;
//! - Plan node prompts read the live agent file instead of the run's Epoch;
//! - compaction in the WebSocket path fails the turn while persisting it;
//! - the desktop path compacts again on every turn and rebinds its Epoch each time.
use crate::support;
use crate::support::{signed, signed::serve};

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

#[derive(Clone, Default)]
struct Mock {
    requests: Arc<Mutex<Vec<(String, Value)>>>,
    release_node_a: Arc<Notify>,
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

fn plan_graph() -> Value {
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

async fn mock_completions(State(mock): State<Mock>, Json(body): Json<Value>) -> String {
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
        (
            "summary",
            "Earlier: the user sent a long note.".to_owned(),
            None,
        )
    } else if system.contains("isolated plan node") {
        if last_user.contains("Evaluate every success criterion") {
            ("verify", verification(&last_user), None)
        } else if last_user.contains("Write part A.") {
            mock.requests
                .lock()
                .unwrap()
                .push(("node-a".into(), body.clone()));
            mock.release_node_a.notified().await;
            return reply("Part A: the opening.".into(), None);
        } else {
            ("node-b", "Part B: the closing.".to_owned(), None)
        }
    } else if last["role"] == "tool" {
        ("chat", "Plan drafted.".to_owned(), None)
    } else if last_user.contains("draft plan") {
        (
            "chat",
            String::new(),
            Some(("plan", json!({"action": "create", "graph": plan_graph()}))),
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
    } else {
        ("chat", "Noted.".to_owned(), None)
    };
    mock.requests
        .lock()
        .unwrap()
        .push((label.to_owned(), body.clone()));
    reply(content, tool)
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
        Self::start_with(home, max_context_tokens, None).await
    }

    async fn start_with(
        home: &Path,
        max_context_tokens: Option<usize>,
        cache_ttl_secs: Option<u64>,
    ) -> Self {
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
        config.background_model = Some(rushdino_common::config::BackgroundModel::new(
            "epoch-mock".to_owned(),
            "gpt-6-astra".to_owned(),
        ));
        config.security.hmac_auth_enabled = true;
        config.agent.max_context_tokens = max_context_tokens;
        if let Some(secs) = cache_ttl_secs {
            config.prompt.cache_ttl_secs = secs;
        }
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
        tokio::time::timeout(Duration::from_secs(20), async {
            while let Some(Ok(frame)) = socket.next().await {
                let Message::Text(text) = frame else { continue };
                let payload: Value = serde_json::from_str(&text).unwrap_or_default();
                match payload["type"].as_str() {
                    Some("assistant_message") if payload.get("plan_id").is_none() => return,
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

    fn last_chat_system(&self) -> String {
        system_of(self.mock.labelled("chat").last().expect("a chat request"))
    }

    async fn wait_for_plan(&self, plan: &str, state: &str) -> Value {
        for _ in 0..200 {
            let detail = self.get(&format!("/api/plans/{plan}")).await;
            if detail["state"] == state {
                return detail;
            }
            assert!(
                !matches!(
                    detail["state"].as_str(),
                    Some("failed" | "cancelled" | "unknown")
                ),
                "plan ended early: {detail}"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("plan {plan} never reached {state}");
    }
}

fn has_new_content(system: &str) -> bool {
    system.contains(SKILL_MARKER) && system.contains(MEMORY_MARKER)
}

async fn edits_apply_on_the_next_turn(home: &Path) -> Value {
    let h = Harness::start(home, None).await;

    h.turn("desktop", "hello one").await;
    let first = h.get("/api/conversations/desktop").await;
    let epoch_one = first["epochId"].as_str().expect("epochId").to_owned();
    assert_eq!(first["pendingChanges"], false, "{first}");
    let system_one = h.last_chat_system();
    let tools_one = h.mock.labelled("chat").last().unwrap()["tools"].clone();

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
    assert!(
        has_new_content(&system_two) && system_two.contains(AGENT_MARKER),
        "the next turn did not take up the edits"
    );
    let applied = h.get("/api/conversations/desktop").await;
    let epoch_two = applied["epochId"].as_str().expect("epochId").to_owned();
    assert_ne!(epoch_two, epoch_one, "{applied}");
    assert_eq!(applied["pendingChanges"], false, "{applied}");

    h.turn("desktop", "hello three").await;
    let system_three = h.last_chat_system();
    assert_eq!(
        system_two, system_three,
        "a turn with no edits changed the cached prefix"
    );
    assert_eq!(
        h.mock.labelled("chat").last().unwrap()["tools"],
        h.mock.labelled("chat")[h.mock.labelled("chat").len() - 2]["tools"],
        "tool definitions changed between turns with no edits"
    );
    let settled = h.get("/api/conversations/desktop").await;
    assert_eq!(settled["epochId"], epoch_two.as_str(), "{settled}");
    assert_eq!(settled["pendingChanges"], false, "{settled}");
    let _ = tools_one;

    let created = h
        .send(
            reqwest::Method::POST,
            "/api/conversations",
            json!({"source": "mobile", "title": "Fresh"}),
        )
        .await;
    let fresh_id = created["id"].as_str().expect("conversation id").to_owned();
    h.turn(&fresh_id, "hello fresh").await;
    assert!(has_new_content(&h.last_chat_system()));
    let fresh = h.get(&format!("/api/conversations/{fresh_id}")).await;
    assert_eq!(
        fresh["epochId"],
        epoch_two.as_str(),
        "same content must share an epoch: {fresh}"
    );

    json!({
        "epochBeforeEdits": epoch_one,
        "pendingAfterEdits": pending["pendingChanges"],
        "epochStillOldBeforeNextTurn": true,
        "epochAfterNextTurn": epoch_two,
        "newContentOnNextTurn": true,
        "prefixStableWithoutEdits": true,
        "newConversationEpoch": fresh["epochId"],
    })
}

async fn compaction_keeps_the_epoch(home: &Path) -> Value {
    let h = Harness::start(home, Some(4_000)).await;

    h.turn("desktop", &format!("long note: {}", "lorem ".repeat(2_200)))
        .await;
    let before = h.get("/api/conversations/desktop").await;
    let epoch_one = before["epochId"].as_str().expect("epochId").to_owned();

    h.edit_skill_and_memory().await;
    h.turn("desktop", "short follow-up").await;
    assert!(
        !h.mock.labelled("summary").is_empty(),
        "compaction never ran"
    );
    assert!(
        has_new_content(&h.last_chat_system()),
        "the edits waited for compaction"
    );
    let compacted = h.get("/api/conversations/desktop").await;
    let epoch_two = compacted["epochId"].as_str().expect("epochId").to_owned();
    assert_ne!(epoch_two, epoch_one, "{compacted}");
    assert_eq!(compacted["pendingChanges"], false, "{compacted}");

    h.turn("desktop", "after compaction").await;
    assert!(
        has_new_content(&h.last_chat_system()),
        "compaction dropped the edits"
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

async fn agent_edit_waits_while_the_cache_is_warm(home: &Path) -> Value {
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
    assert_eq!(after["pendingChanges"], false, "{after}");

    h.turn("desktop", "hello three").await;
    let system_three = h.last_chat_system();
    assert_eq!(
        system_one, system_three,
        "the agent's own edit changed the cached prefix while it was warm"
    );
    let waiting = h.get("/api/conversations/desktop").await;
    assert_eq!(waiting["epochId"], epoch_one.as_str(), "{waiting}");

    h.edit_skill_and_memory().await;
    let pending = h.get("/api/conversations/desktop").await;
    assert_eq!(pending["pendingChanges"], true, "{pending}");
    h.turn("desktop", "hello four").await;
    assert!(
        has_new_content(&h.last_chat_system()),
        "a user's edit after the agent's was held back"
    );
    let applied = h.get("/api/conversations/desktop").await;
    assert_ne!(applied["epochId"], epoch_one.as_str(), "{applied}");

    json!({
        "epochBeforeAgentEdit": epoch_one,
        "epochWhileWarm": waiting["epochId"],
        "prefixStableWhileWarm": true,
        "pendingAfterAgentEdit": after["pendingChanges"],
        "pendingAfterUserEdit": pending["pendingChanges"],
        "epochAfterUserEdit": applied["epochId"],
    })
}

async fn agent_edit_applies_when_the_cache_is_cold(home: &Path) -> Value {
    let h = Harness::start_with(home, None, Some(0)).await;

    h.turn("desktop", "hello one").await;
    let epoch_one = h.get("/api/conversations/desktop").await["epochId"]
        .as_str()
        .expect("epochId")
        .to_owned();

    h.turn("desktop", "remember my preference").await;
    let after = h.get("/api/conversations/desktop").await;
    assert_eq!(after["pendingChanges"], true, "{after}");

    h.turn("desktop", "hello three").await;
    assert!(
        h.last_chat_system().contains(PREFERENCE_MARKER),
        "the agent's edit never applied"
    );
    let applied = h.get("/api/conversations/desktop").await;
    assert_ne!(applied["epochId"], epoch_one.as_str(), "{applied}");

    json!({
        "epochBeforeAgentEdit": epoch_one,
        "pendingAfterAgentEdit": after["pendingChanges"],
        "epochAfterNextTurn": applied["epochId"],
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
    assert_eq!(after["pendingChanges"], true, "{after}");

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

async fn plan_run_keeps_epoch(home: &Path) -> Value {
    let h = Harness::start(home, None).await;

    h.turn("desktop", "draft plan").await;
    let plans = h.get("/api/plans").await;
    let plan = plans["items"][0]["planId"]
        .as_str()
        .expect("plan id")
        .to_owned();
    h.send(
        reqwest::Method::POST,
        &format!("/api/plans/{plan}/commands"),
        json!({"action": "start", "commandId": "epoch-start", "expectedVersion": plans["items"][0]["planVersion"]}),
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
    let running = h.get(&format!("/api/plans/{plan}")).await;
    let run_epoch = running["epochId"]
        .as_str()
        .expect("plan epochId")
        .to_owned();

    h.edit_skill_and_memory().await;
    std::fs::write(
        home.join("agents").join("software-engineer.md"),
        format!("---\nname: software-engineer\ndescription: Edited agent\n---\n\n{AGENT_MARKER} replaced prompt.\n"),
    )
    .expect("edit agent definition");
    h.mock.release_node_a.notify_one();

    let completed = h.wait_for_plan(&plan, "completed").await;
    assert_eq!(completed["epochId"], run_epoch.as_str(), "{completed}");
    let node_b = h.mock.labelled("node-b");
    assert_eq!(node_b.len(), 1);
    let system_a = system_of(&node_a[0]);
    let system_b = system_of(&node_b[0]);
    assert!(system_a.contains("offline smoke-test agent"), "{system_a}");
    assert_eq!(system_a, system_b, "node B left the run's epoch");
    assert!(!system_b.contains(AGENT_MARKER));

    h.turn("desktop", "draft plan").await;
    let plans = h.get("/api/plans").await;
    let second = plans["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["planId"] != plan.as_str())
        .expect("second plan")
        .clone();
    let second_id = second["planId"].as_str().unwrap().to_owned();
    h.send(
        reqwest::Method::POST,
        &format!("/api/plans/{second_id}/commands"),
        json!({"action": "start", "commandId": "epoch-start-2", "expectedVersion": second["planVersion"]}),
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
        "a new plan run must load the edited agent"
    );
    let second_detail = h.get(&format!("/api/plans/{second_id}")).await;
    assert_ne!(second_detail["epochId"], run_epoch.as_str());
    h.mock.release_node_a.notify_one();

    json!({
        "planId": plan,
        "runEpoch": run_epoch,
        "completedEpoch": completed["epochId"],
        "nodeBSystemMatchesNodeA": true,
        "secondRunEpoch": second_detail["epochId"],
        "secondRunLoadsEditedAgent": true,
    })
}

#[tokio::test]
async fn prompt_epochs_apply_changes_on_the_next_turn() {
    let next_turn_home = tempfile::tempdir().expect("temp home");
    let warm_home = tempfile::tempdir().expect("temp home");
    let cold_home = tempfile::tempdir().expect("temp home");
    let compaction_home = tempfile::tempdir().expect("temp home");
    let agent_compaction_home = tempfile::tempdir().expect("temp home");
    let plan_home = tempfile::tempdir().expect("temp home");
    let artifact = json!({
        "nextTurn": edits_apply_on_the_next_turn(next_turn_home.path()).await,
        "agentEditWarm": agent_edit_waits_while_the_cache_is_warm(warm_home.path()).await,
        "agentEditCold": agent_edit_applies_when_the_cache_is_cold(cold_home.path()).await,
        "compaction": compaction_keeps_the_epoch(compaction_home.path()).await,
        "agentEditCompaction": compaction_applies_the_agents_edit(agent_compaction_home.path()).await,
        "planRun": plan_run_keeps_epoch(plan_home.path()).await,
    });
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("prompt_epochs.json");
    std::fs::write(&path, serde_json::to_string_pretty(&artifact).unwrap())
        .expect("write artifact");
}
