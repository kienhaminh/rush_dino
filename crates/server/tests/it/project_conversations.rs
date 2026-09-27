//! H04: coding Activity is attributed to an authenticated project
//! conversation. Production `build_app_with_state`, real migrations, HMAC,
//! a recorded LLM at the HTTP seam, HTTP and WebSocket run admission.
//! Evidence goes to `$CARGO_TARGET_TMPDIR/project_conversations/`.
//!
//! Failure modes this guards:
//! - the project binding is lost on restart, or a generic conversation route
//!   can set one;
//! - a baseline conversation fails to migrate, loses history or gains a
//!   project;
//! - a run claiming another project (HTTP or WebSocket) creates a run before
//!   it is rejected;
//! - owner, role or project fields in requests are silently accepted;
//! - registering a folder creates a conversation binding or widens what an
//!   agent run may do;
//! - project Activity needs a Plan, or shows runs from other projects;
//! - deleting a project deletes or hides its conversation history;
//! - agent commands are not attributed to the conversation's project, or an
//!   agent can name another project through tool fields;
//! - a binding can be created without the signed operator (HMAC off);
//! - the production upgrade path rebuilds instead of upgrading in place.
use crate::support::{self, signed::serve, signed::Signed};

use std::{
    borrow::Cow,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{extract::State, routing::post, Json, Router};
use futures::{SinkExt, StreamExt};
use reqwest::{Method, StatusCode};
use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, Message},
};

const SECRET: &str = "project-conversation-operator-secret";
const BINDING_MIGRATION: i64 = 20260927043000;

type Requests = Arc<Mutex<Vec<Value>>>;

/// A JSON user message becomes one `command` tool call; anything else is
/// answered with plain text.
async fn recorded_llm(State(requests): State<Requests>, Json(body): Json<Value>) -> String {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    requests.lock().unwrap().push(body);
    let last = messages.last().cloned().unwrap_or_default();
    let content = last["content"].as_str().unwrap_or_default();
    let chunk = if last["role"] != "tool" && content.starts_with('{') {
        json!({"choices": [{"index": 0, "delta": {"tool_calls": [{
            "index": 0,
            "id": format!("call_{}", messages.len()),
            "type": "function",
            "function": {"name": "command", "arguments": content},
        }]}, "finish_reason": "tool_calls"}]})
    } else {
        json!({"choices": [{"index": 0, "delta": {"content": "done"}, "finish_reason": "stop"}]})
    };
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

fn config(home: &Path, llm: &str) -> AppConfig {
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("config");
    config.profiles = vec![ProviderProfile {
        id: "recorded".to_owned(),
        name: "recorded".to_owned(),
        provider_kind: Provider::Ollama,
        auth_method: AuthMethod::None,
        default_model: "recorded".to_owned(),
        base_url: Some(llm.to_owned()),
    }];
    config.default_profile_id = Some("recorded".to_owned());
    config.security.hmac_auth_enabled = true;
    config
}

async fn start(home: &Path, llm: &str) -> Signed {
    let app = support::build_test_app(
        home,
        config(home, llm),
        CredentialsConfig {
            api_secret: Some(SECRET.to_owned()),
            ..Default::default()
        },
    )
    .await;
    Signed::new(serve(app).await, SECRET)
}

async fn runs_in(api: &Signed, conversation: &str) -> usize {
    api.get(&format!(
        "/api/runs?conversationId={conversation}&limit=100"
    ))
    .await["items"]
        .as_array()
        .expect("runs")
        .len()
}

/// Submits a run over HTTP and waits for it when admitted.
async fn http_run(api: &Signed, body: Value) -> (StatusCode, Value) {
    let (status, run) = api.call(Method::POST, "/api/runs", Some(body)).await;
    if status.is_success() {
        let id = run["id"].as_str().expect("run id");
        let waited = api
            .get(&format!(
                "/api/runs/{id}/wait?timeoutMs=30000&requireTerminal=true"
            ))
            .await;
        return (status, waited);
    }
    (status, run)
}

/// The first `run_accepted` or `error` frame for one WebSocket chat message.
async fn ws_submit(api: &Signed, payload: Value) -> Value {
    let url = api.base.replacen("http://", "ws://", 1) + "/api/ws/chat";
    let mut request = url.into_client_request().expect("ws request");
    request.headers_mut().insert(
        "authorization",
        support::signed::authorization(SECRET, "GET", "/api/ws/chat", b"")
            .parse()
            .unwrap(),
    );
    let (mut socket, _) = connect_async(request).await.expect("connect ws");
    socket
        .send(Message::Text(payload.to_string()))
        .await
        .expect("send");
    let frame = tokio::time::timeout(Duration::from_secs(20), async {
        while let Some(Ok(frame)) = socket.next().await {
            let Message::Text(text) = frame else { continue };
            let payload: Value = serde_json::from_str(&text).unwrap_or_default();
            if matches!(payload["type"].as_str(), Some("run_accepted" | "error")) {
                return payload;
            }
        }
        panic!("socket closed");
    })
    .await
    .expect("frame within timeout");
    let _ = socket.close(None).await;
    frame
}

async fn bindings(api: &Signed) -> Vec<(Value, Value)> {
    api.get("/api/conversations").await["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (c["id"].clone(), c["projectId"].clone()))
        .collect()
}

fn last_tool_result(requests: &Requests) -> Value {
    let requests = requests.lock().unwrap();
    let messages = requests.last().expect("llm request")["messages"].clone();
    let content = messages
        .as_array()
        .and_then(|all| all.iter().rev().find(|m| m["role"] == "tool"))
        .and_then(|m| m["content"].as_str())
        .unwrap_or_else(|| panic!("no tool result in {messages}"))
        .to_owned();
    serde_json::from_str(&content).expect("tool result envelope")
}

struct Evidence(Vec<Value>);

impl Evidence {
    fn record(&mut self, case: &str, detail: Value) {
        let seq = self.0.len() + 1;
        self.0
            .push(json!({"seq": seq, "case": case, "detail": detail}));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn coding_activity_is_bound_to_its_project_conversation() {
    let mut evidence = Evidence(Vec::new());
    let requests: Requests = Arc::default();
    let llm = serve(
        Router::new()
            .route("/v1/chat/completions", post(recorded_llm))
            .with_state(requests.clone()),
    )
    .await;
    let home = tempfile::tempdir().expect("home");
    let folder = tempfile::tempdir().expect("project folder");
    let api = start(home.path(), &llm).await;

    let project_a = api.post("/api/projects", json!({"name": "Alpha"})).await;
    let project_b = api.post("/api/projects", json!({"name": "Beta"})).await;
    let a = project_a["id"].as_str().unwrap().to_owned();
    let b = project_b["id"].as_str().unwrap().to_owned();

    // Authenticated creation binds the conversation to its project.
    let (status, conversation) = api
        .call(
            Method::POST,
            &format!("/api/projects/{a}/conversations"),
            Some(json!({"title": "Alpha work"})),
        )
        .await;
    evidence.record(
        "bind.create",
        json!({"status": status.as_u16(), "body": conversation}),
    );
    assert_eq!(status, StatusCode::CREATED, "{conversation}");
    assert_eq!(conversation["projectId"], a);
    assert_eq!(conversation["ownerId"], "local");
    assert_eq!(conversation["kind"], "user");
    let conv_a = conversation["id"].as_str().unwrap().to_owned();
    let conv_b = api
        .post(&format!("/api/projects/{b}/conversations"), json!({}))
        .await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (status, _) = api
        .call(
            Method::POST,
            "/api/projects/proj_missing/conversations",
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Request fields cannot assign ownership, role or project.
    for (path, body) in [
        (
            format!("/api/projects/{a}/conversations"),
            json!({"title": "x", "ownerId": "agent"}),
        ),
        (
            format!("/api/projects/{a}/conversations"),
            json!({"title": "x", "role": "pm"}),
        ),
        (
            format!("/api/projects/{a}/conversations"),
            json!({"projectId": b}),
        ),
        (
            "/api/conversations".to_owned(),
            json!({"title": "x", "projectId": a}),
        ),
        (
            "/api/runs".to_owned(),
            json!({"message": "hi", "conversationId": conv_a, "role": "pm"}),
        ),
        (
            "/api/runs".to_owned(),
            json!({"message": "hi", "conversationId": conv_a, "ownerId": "x"}),
        ),
    ] {
        let (status, body) = api.call(Method::POST, &path, Some(body.clone())).await;
        evidence.record(
            "fields.rejected",
            json!({"path": path, "status": status.as_u16()}),
        );
        assert!(status.is_client_error(), "{path} accepted {body}");
    }
    assert_eq!(runs_in(&api, &conv_a).await, 0);

    // A run claiming another project is rejected before any run exists.
    let (status, rejected) = http_run(
        &api,
        json!({"message": "hi", "conversationId": conv_a, "projectId": b}),
    )
    .await;
    evidence.record(
        "admission.http_mismatch",
        json!({"status": status.as_u16(), "body": rejected}),
    );
    assert_eq!(status, StatusCode::CONFLICT, "{rejected}");
    let (status, _) = http_run(
        &api,
        json!({"message": "hi", "conversationId": "desktop", "projectId": a}),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "unbound conversation claimed a project"
    );
    let frame = ws_submit(
        &api,
        json!({"conversation_id": conv_a, "message": "hi", "project_id": b}),
    )
    .await;
    evidence.record("admission.ws_mismatch", frame.clone());
    assert_eq!(frame["type"], "error", "{frame}");
    assert_eq!(runs_in(&api, &conv_a).await, 0);
    assert_eq!(runs_in(&api, "desktop").await, 0);

    // Matching Activity runs and its commands are attributed to the project.
    let status_call = json!({"commandId": "system.status", "contractVersion": 1, "arguments": {}});
    let (status, run) = http_run(
        &api,
        json!({"message": status_call.to_string(), "conversationId": conv_a, "projectId": a}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{run}");
    let attributed = last_tool_result(&requests);
    evidence.record("attribution.http", attributed.clone());
    assert_eq!(attributed["data"]["project"]["id"], a, "{attributed}");
    assert_eq!(attributed["trace"]["projectId"], a, "{attributed}");
    for call in [
        json!({"commandId": "system.status", "contractVersion": 1, "arguments": {}, "projectId": b}),
        json!({"commandId": "system.status", "contractVersion": 1, "arguments": {"projectId": b}}),
    ] {
        http_run(
            &api,
            json!({"message": call.to_string(), "conversationId": conv_a}),
        )
        .await;
        let refused = last_tool_result(&requests);
        evidence.record("attribution.agent_fields", refused.clone());
        assert_eq!(refused["error"]["code"], "invalid_arguments", "{refused}");
    }
    http_run(
        &api,
        json!({"message": status_call.to_string(), "conversationId": conv_a}),
    )
    .await;
    assert_eq!(last_tool_result(&requests)["data"]["project"]["id"], a);
    let frame = ws_submit(
        &api,
        json!({"conversation_id": conv_a, "message": "hello", "project_id": a}),
    )
    .await;
    evidence.record("admission.ws_match", frame.clone());
    assert_eq!(frame["type"], "run_accepted", "{frame}");
    let ws_run = frame["run_id"].as_str().unwrap().to_owned();
    api.get(&format!(
        "/api/runs/{ws_run}/wait?timeoutMs=30000&requireTerminal=true"
    ))
    .await;
    let (_, _) = http_run(&api, json!({"message": "beta", "conversationId": conv_b})).await;

    // Project Activity: bound conversations and their runs, no Plan.
    let detail = api.get(&format!("/api/projects/{a}")).await;
    evidence.record("activity.detail", detail.clone());
    let conversations: Vec<&str> = detail["conversations"]
        .as_array()
        .expect("conversations")
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    assert_eq!(conversations, [conv_a.as_str()]);
    let activity = detail["activity"].as_array().expect("activity");
    assert_eq!(activity.len(), 5, "{detail}");
    let ids: Vec<&str> = activity.iter().map(|r| r["id"].as_str().unwrap()).collect();
    assert!(ids.contains(&run["id"].as_str().unwrap()) && ids.contains(&ws_run.as_str()));
    for item in activity {
        assert_eq!(item["conversationId"], conv_a.as_str());
        assert_eq!(item["state"], "completed", "{item}");
    }
    assert_eq!(detail["plans"], json!([]));
    assert_eq!(detail["project"]["planCount"], 0);
    let listed = api.get(&format!("/api/projects/{a}/conversations")).await;
    assert_eq!(listed["items"].as_array().unwrap().len(), 1);

    // Registering a folder creates no binding and no authority.
    let exec_call = json!({"commandId": "catalog.list", "contractVersion": 1, "arguments": {"scope": "exec", "availableOnly": false}});
    http_run(
        &api,
        json!({"message": exec_call.to_string(), "conversationId": conv_a}),
    )
    .await;
    let before = last_tool_result(&requests);
    let conversations_before = bindings(&api).await;
    api.post(
        &format!("/api/projects/{b}/folders"),
        json!({"path": folder.path().display().to_string()}),
    )
    .await;
    api.post(
        &format!("/api/projects/{a}/folders"),
        json!({"path": folder.path().display().to_string()}),
    )
    .await;
    http_run(
        &api,
        json!({"message": exec_call.to_string(), "conversationId": conv_a}),
    )
    .await;
    let after = last_tool_result(&requests);
    evidence.record(
        "folders.no_grant",
        json!({"before": before["data"], "after": after["data"]}),
    );
    assert_eq!(before["data"], after["data"]);
    for command in after["data"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|command| command["id"] != "exec.task")
    {
        assert_eq!(command["availability"], "backend_unavailable", "{command}");
    }
    assert_eq!(bindings(&api).await, conversations_before);
    let beta = api.get(&format!("/api/projects/{b}")).await;
    let beta_conversations: Vec<&str> = beta["conversations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    assert_eq!(beta_conversations, [conv_b.as_str()]);

    // The binding survives a restart on the same home.
    drop(api);
    let api = start(home.path(), &llm).await;
    let listed = api.get("/api/conversations").await;
    let restored = listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == conv_a.as_str())
        .expect("conversation after restart")
        .clone();
    evidence.record("restart.binding", restored.clone());
    assert_eq!(restored["projectId"], a);
    let detail = api.get(&format!("/api/conversations/{conv_a}")).await;
    assert_eq!(detail["projectId"], a);
    let (status, _) = http_run(
        &api,
        json!({"message": "hi", "conversationId": conv_a, "projectId": b}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Deleting a project keeps its conversation history, unbound.
    let history_before = api.get(&format!("/api/conversations/{conv_b}")).await["messages"].clone();
    api.call(Method::DELETE, &format!("/api/projects/{b}"), None)
        .await;
    let orphan = api.get(&format!("/api/conversations/{conv_b}")).await;
    evidence.record("delete.history", json!({"projectId": orphan["projectId"], "messages": orphan["messages"].as_array().map(Vec::len)}));
    assert_eq!(orphan["projectId"], Value::Null);
    assert_eq!(orphan["messages"], history_before);
    assert!(!history_before.as_array().unwrap().is_empty());

    let unsigned = unsigned_binding_is_refused(&llm).await;
    evidence.record("bind.unsigned", unsigned);
    let upgrade = baseline_conversation_upgrades(&llm).await;
    evidence.record("migration.baseline", upgrade);
    write_evidence(&evidence);
}

/// A database at the last migration before the binding keeps its history
/// and gains a null association.
async fn baseline_conversation_upgrades(llm: &str) -> Value {
    let home = tempfile::tempdir().expect("baseline home");
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("home");
    let pool = rushdino_common::db::init_pool(&home.path().join("data.db"))
        .await
        .expect("pool");
    let mut migrator = sqlx::migrate!("../common/migrations");
    let earlier: Vec<_> = migrator
        .iter()
        .filter(|m| m.version < BINDING_MIGRATION)
        .cloned()
        .collect();
    assert!(
        earlier.len() < migrator.iter().count(),
        "binding migration exists"
    );
    migrator.migrations = Cow::Owned(earlier);
    migrator
        .run(&pool)
        .await
        .expect("migrate to the prior schema");
    sqlx::query(
        "INSERT INTO conversations (id, title, kind, owner_id, source, created_at, updated_at)
         VALUES ('legacy', 'Legacy', 'user', 'local', 'desktop', '2026-09-26T00:00:00Z', '2026-09-26T00:00:00Z')",
    )
    .execute(&pool)
    .await
    .expect("legacy conversation");
    sqlx::query(
        "INSERT INTO messages (id, conversation_id, role, content, created_at)
         VALUES ('legacy-1', 'legacy', 'user', 'kept history', '2026-09-26T00:00:00Z')",
    )
    .execute(&pool)
    .await
    .expect("legacy message");
    pool.close().await;

    let db = home.path().join("data.db");
    rushdino_common::db::open_and_migrate(&db)
        .await
        .expect("production upgrade")
        .close()
        .await;
    let backups: Vec<String> = std::fs::read_dir(home.path())
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|name| name.contains("pre-baseline"))
        .collect();
    assert!(
        backups.is_empty(),
        "upgrade rebuilt the database: {backups:?}"
    );
    let api = start(home.path(), llm).await;
    let detail = api.get("/api/conversations/legacy").await;
    assert_eq!(detail["projectId"], Value::Null, "{detail}");
    assert_eq!(detail["messages"][0]["content"], "kept history", "{detail}");
    let listed = api.get("/api/conversations").await;
    let legacy = listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "legacy")
        .expect("legacy listed")
        .clone();
    assert_eq!(legacy["projectId"], Value::Null);
    let project = api.post("/api/projects", json!({"name": "Later"})).await;
    let (status, _) = http_run(
        &api,
        json!({"message": "hi", "conversationId": "legacy", "projectId": project["id"]}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    json!({"legacy": legacy, "messages": detail["messages"].as_array().map(Vec::len)})
}

/// With HMAC off the legacy API is open, but binding still needs the
/// signed operator.
async fn unsigned_binding_is_refused(llm: &str) -> Value {
    let home = tempfile::tempdir().expect("unsigned home");
    let mut config = config(home.path(), llm);
    config.security.hmac_auth_enabled = false;
    let app = support::build_test_app(home.path(), config, CredentialsConfig::default()).await;
    let base = serve(app).await;
    let client = reqwest::Client::new();
    let project: Value = client
        .post(format!("{base}/api/projects"))
        .json(&json!({"name": "Open"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let response = client
        .post(format!(
            "{base}/api/projects/{}/conversations",
            project["id"].as_str().unwrap()
        ))
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    let status = response.status();
    let body: Value = response.json().await.unwrap_or(Value::Null);
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    let listed: Value = client
        .get(format!("{base}/api/conversations"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .all(|c| c["projectId"].is_null()));
    json!({"status": status.as_u16(), "body": body})
}

fn write_evidence(evidence: &Evidence) {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("project_conversations");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("evidence dir");
    let commit = std::process::Command::new("git")
        .args(["rev-parse", "HEAD"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_default();
    let manifest = json!({
        "scenario": "H04 project conversation binding (A27 part)",
        "commit": commit,
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "bindingMigration": BINDING_MIGRATION,
        "catalogHash": rushdino_common::commands::Catalog::compiled().hash(),
        "model": "recorded OpenAI-compatible stream (no live inference)",
        "runtimeHome": "disposable tempdirs, removed after the test",
        "events": evidence.0.len(),
    });
    let events: String = evidence.0.iter().map(|e| format!("{e}\n")).collect();
    let files = [
        (
            "manifest.json",
            serde_json::to_string_pretty(&manifest).unwrap() + "\n",
        ),
        ("events.jsonl", events),
        (
            "REPLAY.txt",
            "cargo test -p rushdino-server --test it project_conversations:: -- --nocapture\n"
                .to_owned(),
        ),
    ];
    let mut sums = String::new();
    for (name, content) in &files {
        std::fs::write(dir.join(name), content).expect("write evidence");
        sums.push_str(&format!(
            "{:x}  {name}\n",
            Sha256::digest(content.as_bytes())
        ));
    }
    std::fs::write(dir.join("SHA256SUMS"), sums).expect("write sums");
}
