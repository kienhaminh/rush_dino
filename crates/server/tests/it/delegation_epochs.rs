//! Delegated and inbox agent runs take their agent prompt from an Epoch.
//! A mock OpenAI-compatible provider records every request:
//! - two delegations to one agent from the desktop conversation send
//!   byte-identical system prompts and tools while the task history grows, and
//!   their `llm_call` Spans share the desktop Epoch and one `prefixDigest`
//!   without `cache_prefix_changed`;
//! - an agent-file edit sets `pendingChanges`; ordinary delegations keep the old Epoch until reset,
//!   then the edited prompt is used and remains stable;
//! - delegating, inside one Main turn, to an agent that turn created fails with
//!   `agent_not_in_epoch`; from the next turn it works;
//! - two inbox messages to one agent reuse its Epoch; an edit to that agent reaches its next inbox
//!   turn after reset, and the one after that keeps it.
//!
//! Writes the evidence to `$CARGO_TARGET_TMPDIR/delegation_epochs.json`.
//!
//! Failure modes this guards:
//! - delegation or inbox turns read the agent prompt from disk on every call;
//! - task history or parent context stays in the system message, so the
//!   prefix changes after every delegation;
//! - delegation Spans leave `epochId` empty, so the prefix check skips them;
//! - an agent missing from the Epoch silently falls back to the live file;
//! - an edit never reaches delegation or inbox turns;
//! - every inbox message binds a fresh Epoch.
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

const SECRET: &str = "delegation-epochs-secret";
const INBOX_INTRO: &str = "You received an inter-agent inbox message.";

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

    fn last_tool_result(&self) -> String {
        self.bodies("operator")
            .iter()
            .rev()
            .find_map(|body| {
                let last = body["messages"].as_array()?.last()?.clone();
                (last["role"] == "tool").then(|| text_of(&last))
            })
            .unwrap_or_default()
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

fn system_of(body: &Value) -> String {
    text_of(&body["messages"][0])
}

/// Delegated runs send `task:<n>`; inbox runs send the inbox intro;
/// operator turns send `call <tool> <json args>`.
async fn completions(State(mock): State<Mock>, Json(body): Json<Value>) -> String {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let last = messages.last().cloned().unwrap_or_default();
    let last_text = text_of(&last);
    let (label, reply_body) = if last["role"] == "tool" {
        if last_text.contains("created") {
            let args = json!({"agent_name": "late", "task": "task:in-turn"}).to_string();
            ("operator", reply("", Some(("delegate", &args))))
        } else {
            ("operator", reply("Done.", None))
        }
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

fn write_agent(home: &Path, name: &str, prompt: &str, inbox: bool) {
    std::fs::write(
        home.join("agents").join(format!("{name}.md")),
        format!(
            "---\nname: {name}\ndescription: probe agent\ntools: read\ninbox_enabled: {inbox}\n---\n\n{prompt}\n"
        ),
    )
    .expect("write agent");
}

struct Harness {
    api: Signed,
    mock: Mock,
}

impl Harness {
    async fn start(home: &Path) -> Self {
        let mock = Mock::default();
        let mock_base = serve(
            Router::new()
                .merge(support::responses_mock::routes(post(completions)))
                .with_state(mock.clone()),
        )
        .await;
        rushdino_common::init::ensure_rushdino_dir_at(home).expect("create home");
        std::fs::write(home.join("IDENTITY.md"), "Name: Probe").expect("finish onboarding");
        std::fs::remove_file(home.join("BOOTSTRAP.md")).expect("finish onboarding");
        write_agent(home, "researcher", "You research. PROMPT_V1", false);
        write_agent(home, "writer", "You write. PROMPT_V1", true);
        let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
        config.profiles = vec![ProviderProfile {
            id: "delegation-mock".to_owned(),
            name: "delegation-mock".to_owned(),
            provider_kind: Provider::OpenAI,
            auth_method: AuthMethod::ApiKey,
            base_url: Some(format!("{mock_base}/v1")),
        }];
        config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
            profile_id: "delegation-mock".to_owned(),
            model: "gpt-4.1".to_owned(),
        });
        let mut credentials = CredentialsConfig {
            api_secret: Some(SECRET.to_owned()),
            ..Default::default()
        };
        credentials.profiles.insert(
            "delegation-mock".to_owned(),
            ProfileSecrets {
                api_key: Some("test-key".to_owned()),
                ..Default::default()
            },
        );
        let app = support::build_test_app(home, config, credentials).await;
        Self {
            api: Signed::new(serve(app).await, SECRET),
            mock,
        }
    }

    async fn call(&self, tool: &str, args: Value) {
        self.api
            .turn("desktop", &format!("call {tool} {args}"))
            .await;
    }

    async fn reset(&self, conversation: &str) {
        self.api
            .post(&format!("/api/sessions/{conversation}/reset"), json!({}))
            .await;
    }

    async fn delegate(&self, agent: &str, task: &str) -> Option<Value> {
        let before = self.mock.bodies("delegate").len();
        self.call("delegate", json!({"agent_name": agent, "task": task}))
            .await;
        self.mock.bodies("delegate").get(before).cloned()
    }

    async fn send_inbox(&self, content: &str) -> Value {
        let before = self.mock.bodies("inbox").len();
        self.api
            .post(
                "/api/agent-tools/inbox",
                json!({"args": {"action": "send", "from": "main", "to": "writer", "content": content}}),
            )
            .await;
        self.mock.wait_for("inbox", before + 1).await[before].clone()
    }

    async fn epoch(&self, path: &str) -> Value {
        let path = if path.contains('?') {
            path.to_owned()
        } else {
            format!("{path}?pending=true")
        };
        let detail = self.api.get(&path).await;
        json!({"epochId": detail["epochId"], "pendingChanges": detail["pendingChanges"]})
    }

    async fn llm_calls(&self, conversation: &str, count: usize) -> Vec<Value> {
        for _ in 0..100 {
            let mut calls = Vec::new();
            let roots = self.api.get("/api/traces?limit=200").await;
            for root in roots["items"].as_array().expect("trace items") {
                let trace = root["traceId"].as_str().expect("trace id");
                let detail = self.api.get(&format!("/api/traces/{trace}")).await;
                calls.extend(
                    detail["spans"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|s| s["kind"] == "llm_call" && s["conversationId"] == conversation),
                );
            }
            if calls.len() >= count {
                calls.sort_by(|a, b| a["startedAt"].as_str().cmp(&b["startedAt"].as_str()));
                return calls;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("fewer than {count} llm_call spans for {conversation}");
    }
}

fn prefix(body: &Value) -> Value {
    json!({"system": body["messages"][0], "tools": body["tools"]})
}

async fn delegation(home: &Path) -> Value {
    let h = Harness::start(home).await;
    h.api.turn("desktop", "hello").await;
    let bound = h.epoch("/api/conversations/desktop?pending=true").await;
    let epoch = bound["epochId"].as_str().expect("desktop epoch").to_owned();

    let first = h.delegate("researcher", "task:1").await.expect("first run");
    let second = h
        .delegate("researcher", "task:2")
        .await
        .expect("second run");
    assert_eq!(prefix(&first), prefix(&second), "prefix changed");
    let first_messages: Vec<_> = first["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| !support::is_runtime_context(message))
        .collect();
    let second_messages: Vec<_> = second["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| !support::is_runtime_context(message))
        .collect();
    assert_eq!(first_messages.len(), 2, "{first}");
    let context = text_of(second_messages[1]);
    assert!(
        context.contains("Your Task History") && context.contains("task:1"),
        "task history is not per-call context: {context}"
    );
    assert!(!system_of(&second).contains("Task History"));

    let calls = h.llm_calls("researcher", 2).await;
    for call in &calls {
        assert_eq!(call["epochId"], epoch.as_str(), "{call}");
        assert_eq!(
            call["attributes"]["prefixDigest"], calls[0]["attributes"]["prefixDigest"],
            "{call}"
        );
        assert!(
            call["attributes"].get("cache_prefix_changed").is_none(),
            "{call}"
        );
    }

    write_agent(home, "researcher", "You research. PROMPT_V2", false);
    let pending = h.epoch("/api/conversations/desktop?pending=true").await;
    assert_eq!(pending["pendingChanges"], true, "{pending}");
    assert_eq!(pending["epochId"], epoch.as_str(), "{pending}");
    let still_bound = h
        .delegate("researcher", "task:3-before-reset")
        .await
        .expect("bound run");
    assert!(!system_of(&still_bound).contains("PROMPT_V2"));
    assert_eq!(
        h.epoch("/api/conversations/desktop?pending=true").await["epochId"],
        epoch
    );

    h.reset("desktop").await;
    let edited = h.delegate("researcher", "task:3").await.expect("third run");
    assert!(system_of(&edited).contains("PROMPT_V2"), "edit not applied");
    let applied = h.epoch("/api/conversations/desktop?pending=true").await;
    let new_epoch = applied["epochId"].as_str().expect("new epoch").to_owned();
    assert_ne!(new_epoch, epoch, "{applied}");
    assert_eq!(applied["pendingChanges"], false, "{applied}");
    let stable = h
        .delegate("researcher", "task:4")
        .await
        .expect("fourth run");
    assert_eq!(
        prefix(&stable),
        prefix(&edited),
        "prefix changed with no edit"
    );

    h.api
        .post(
            "/api/agents",
            json!({
                "name": "late", "description": "arrived late", "systemPrompt": "You arrived late. LATE_PROMPT",
                "tools": "read", "temperament": "diligent", "inboxEnabled": false, "create": true
            }),
        )
        .await;
    assert!(h.delegate("late", "task:early").await.is_none());
    let refused = h.mock.last_tool_result();
    assert!(refused.contains("agent_not_in_epoch: late"), "{refused}");
    h.reset("desktop").await;
    let late = h.delegate("late", "task:late").await.expect("late run");
    assert!(system_of(&late).contains("LATE_PROMPT"));
    let after = h.llm_calls("researcher", 5).await;
    assert_eq!(after[3]["epochId"], new_epoch.as_str(), "{}", after[3]);

    json!({
        "desktopEpoch": epoch,
        "prefixDigest": calls[0]["attributes"]["prefixDigest"],
        "systemPromptBytes": system_of(&first).len(),
        "pendingAfterEdit": pending["pendingChanges"],
        "editAfterReset": true,
        "epochAfterEdit": new_epoch,
        "agentCreatedInTurnRefused": refused,
        "agentCreatedInTurnWorksNext": true,
    })
}

async fn inbox(home: &Path) -> Value {
    let h = Harness::start(home).await;
    let session = "/api/sessions/inbox-writer@desktop";

    let first = h.send_inbox("one").await;
    let bound = h.epoch(session).await;
    let second = h.send_inbox("two").await;
    assert_eq!(h.epoch(session).await["epochId"], bound["epochId"]);
    assert_eq!(prefix(&first), prefix(&second), "inbox prefix changed");

    write_agent(home, "writer", "You write. PROMPT_V2", true);
    let pending = h.epoch(session).await;
    assert_eq!(pending["pendingChanges"], true, "{pending}");
    let calls = h.llm_calls("inbox-writer@desktop", 2).await;
    for call in &calls {
        assert_eq!(call["epochId"], bound["epochId"], "{call}");
        assert!(
            call["attributes"].get("cache_prefix_changed").is_none(),
            "{call}"
        );
    }

    let old_prompt = h.send_inbox("three-before-reset").await;
    assert!(!system_of(&old_prompt).contains("PROMPT_V2"));
    assert_eq!(h.epoch(session).await["epochId"], bound["epochId"]);
    h.api.post(&format!("{session}/reset"), json!({})).await;
    let third = h.send_inbox("three").await;
    assert!(system_of(&third).contains("PROMPT_V2"), "edit not applied");
    let rebound = h.epoch(session).await;
    assert_ne!(rebound["epochId"], bound["epochId"], "{rebound}");
    assert_eq!(rebound["pendingChanges"], false, "{rebound}");
    let fourth = h.send_inbox("four").await;
    assert_eq!(
        prefix(&fourth),
        prefix(&third),
        "prefix changed with no edit"
    );
    assert_eq!(h.epoch(session).await["epochId"], rebound["epochId"]);

    json!({
        "epochBefore": bound["epochId"],
        "sharedEpochCalls": calls.len(),
        "pendingAfterEdit": pending["pendingChanges"],
        "epochAfterEdit": rebound["epochId"],
        "editAfterReset": true,
    })
}

#[tokio::test]
async fn delegation_and_inbox_turns_use_the_epoch_agent_prompt() {
    let delegation_home = tempfile::tempdir().expect("temp home");
    let inbox_home = tempfile::tempdir().expect("temp home");
    let (delegation, inbox) =
        tokio::join!(delegation(delegation_home.path()), inbox(inbox_home.path()));
    let artifact = json!({"delegation": delegation, "inbox": inbox});
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("delegation_epochs.json");
    std::fs::write(&path, serde_json::to_string_pretty(&artifact).unwrap())
        .expect("write artifact");
}

#[tokio::test]
async fn named_agent_guidance_reaches_only_its_recipient_after_epoch_refresh() {
    let home = tempfile::tempdir().expect("temp home");
    let h = Harness::start(home.path()).await;
    let pool = rushdino_common::db::open_and_migrate(&home.path().join("data.db"))
        .await
        .unwrap();
    h.api.turn("desktop", "hello").await;
    sqlx::query("INSERT INTO derived_records (id, scope, kind, subject, attribute, claim_scope, polarity, target, text, status, created_at, updated_at) VALUES ('test-guidance', 'global', 'guidance', 's', 'a', 'global', 'positive', 'agent:writer', 'When writing, include the frozen guidance marker.', 'active', 'now', 'now')")
        .execute(&pool).await.unwrap();
    let before = h
        .delegate("writer", "task:before")
        .await
        .expect("writer before reset");
    assert!(!system_of(&before).contains("frozen guidance marker"));
    h.reset("desktop").await;
    let writer = h
        .delegate("writer", "task:writer")
        .await
        .expect("writer after reset");
    let researcher = h
        .delegate("researcher", "task:researcher")
        .await
        .expect("researcher after reset");
    assert!(system_of(&writer).contains("frozen guidance marker"));
    assert!(!system_of(&researcher).contains("frozen guidance marker"));
    let inbox = h.send_inbox("check guidance").await;
    assert!(system_of(&inbox).contains("frozen guidance marker"));
    sqlx::query("UPDATE derived_records SET status='retired' WHERE id='test-guidance'")
        .execute(&pool)
        .await
        .unwrap();
    let retained = h
        .delegate("writer", "task:retained")
        .await
        .expect("writer before next reset");
    assert!(system_of(&retained).contains("frozen guidance marker"));
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("named_agent_guidance.json");
    std::fs::write(path, serde_json::to_string_pretty(&json!({"before": system_of(&before), "writer": system_of(&writer), "researcher": system_of(&researcher), "inbox": system_of(&inbox), "retained": system_of(&retained)})).unwrap()).unwrap();
}
