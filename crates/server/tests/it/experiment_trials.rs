//! Trials over the HTTP API, with two mock OpenAI models on two profiles and
//! a Project folder:
//! - one input against two Variants runs two Trials whose Spans carry the
//!   Experiment, Variant and Trial ids and each Variant's model, and nothing
//!   reaches the desktop conversation;
//! - each Trial's `write` shows only in its own diff artifact; the Project
//!   folder is untouched;
//! - `bash` runs confined on macOS (its write into the Project folder is
//!   denied) and is blocked elsewhere;
//! - an `agent_inbox` send gets the trial result: no message is stored and no
//!   receiver runs in a real agent workspace;
//! - both Variants fetch the same URL and get byte-identical results, from one
//!   network request; the page summary is metered under `experiment`;
//! - with the experiment cap reached after one Trial, the rest stop with a
//!   `control` Span; with the global cap reached, a Trial stops before any call.
//!
//! Writes the Trials and Spans to `$CARGO_TARGET_TMPDIR/experiment_trials.json`.
//!
//! Failure modes this guards:
//! - a Trial runs on the engine's model instead of its Variant's;
//! - Spans below the Trial root (LLM calls, tools, summaries) lose the ids;
//! - `write` resolves against the live workspace, or the copy is shared;
//! - a blocked tool still executes behind a trial result, or `bash` writes
//!   outside the copy;
//! - parallel Variants both miss the web cache and fetch twice;
//! - Trial calls are metered under another origin, so the experiment cap never trips;
//! - later Trials still run after the cap, or stop without a `control` Span;
//! - the experiment cap replaces the global cap instead of adding to it.
use crate::support;

use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};

use axum::{
    body::{to_bytes, Body},
    extract::State,
    http::{Method, Request, StatusCode},
    routing::{get, post},
    Json, Router,
};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use sqlx::Row;
use support::{
    server::{open_db, wait_until, write_artifact},
    signed::serve,
    two_part_plan::text_of,
};
use tower::util::ServiceExt;

const MODEL_A: &str = "gpt-6-astra";
const MODEL_B: &str = "gpt-6-sol";
const PAGE: &str = "<html><body><nav>Menu</nav><main><p>Trial fact: 42</p></main></body></html>";

#[derive(Default)]
struct Mock {
    /// (model, label) per served call.
    calls: Mutex<Vec<(String, String)>>,
    page_hits: AtomicUsize,
    base: Mutex<String>,
    marker: Mutex<String>,
}

type Shared = Arc<Mock>;

pub(crate) fn tool_call(name: &str, arguments: Value) -> Value {
    json!({
        "id": format!("call_{}", uuid::Uuid::new_v4().simple()),
        "type": "function",
        "function": {"name": name, "arguments": arguments.to_string()},
    })
}

async fn completions(State(mock): State<Shared>, Json(body): Json<Value>) -> String {
    let model = body["model"].as_str().unwrap_or_default().to_owned();
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let system = messages.first().map(text_of).unwrap_or_default();
    let first_user = messages
        .iter()
        .find(|m| m["role"] == "user" && !support::is_runtime_context(m))
        .map(text_of)
        .unwrap_or_default();
    let after_tools = messages.last().is_some_and(|m| m["role"] == "tool");
    let url = format!("{}/page", mock.base.lock().unwrap());
    let marker = mock.marker.lock().unwrap().clone();

    let (label, calls, text) = if system.contains("web content extraction") {
        (
            "summary",
            vec![],
            "Summary: the trial fact is 42.".to_owned(),
        )
    } else if first_user.starts_with("phase1") && !after_tools {
        let who = if model == MODEL_A { "A" } else { "B" };
        let mut calls = vec![
            tool_call(
                "write",
                json!({"path": "notes.md", "content": format!("from {who}")}),
            ),
            tool_call("web_fetch", json!({"url": url})),
        ];
        if model == MODEL_A {
            calls.push(tool_call(
                "bash",
                json!({"command": format!("touch {marker}")}),
            ));
            calls.push(tool_call(
                "agent_inbox",
                json!({"action": "send", "from": "main", "to": "software-engineer", "content": "run this"}),
            ));
        }
        ("tools", calls, String::new())
    } else {
        ("answer", vec![], format!("done by {model}"))
    };
    mock.calls
        .lock()
        .unwrap()
        .push((model.clone(), label.to_owned()));

    sse(calls, &text)
}

/// One streamed completion: tool calls if any, else `text`.
pub(crate) fn sse(calls: Vec<Value>, text: &str) -> String {
    let delta = if calls.is_empty() {
        json!({"content": text})
    } else {
        let indexed: Vec<Value> = calls
            .into_iter()
            .enumerate()
            .map(|(index, mut call)| {
                call["index"] = index.into();
                call
            })
            .collect();
        json!({"tool_calls": indexed})
    };
    let finish = if delta.get("tool_calls").is_some() {
        "tool_calls"
    } else {
        "stop"
    };
    let chunk = json!({
        "id": "x", "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": delta, "finish_reason": finish}],
    });
    let usage = json!({
        "id": "x", "object": "chat.completion.chunk", "choices": [],
        "usage": {"prompt_tokens": 1000, "completion_tokens": 100, "total_tokens": 1100},
    });
    format!("data: {chunk}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
}

async fn page(State(mock): State<Shared>) -> ([(&'static str, &'static str); 1], &'static str) {
    mock.page_hits.fetch_add(1, Ordering::SeqCst);
    ([("content-type", "text/html")], PAGE)
}

pub(crate) async fn send(
    app: &Router,
    method: Method,
    uri: &str,
    body: Value,
) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .expect("build request"),
        )
        .await
        .expect("send request");
    let status = response.status();
    let payload = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("read body");
    (
        status,
        serde_json::from_slice(&payload).unwrap_or(Value::Null),
    )
}

pub(crate) fn profile(id: &str, model: &str, base: &str) -> ProviderProfile {
    ProviderProfile {
        id: id.to_owned(),
        name: id.to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        default_model: model.to_owned(),
        base_url: Some(format!("{base}/v1")),
    }
}

pub(crate) fn secret() -> ProfileSecrets {
    ProfileSecrets {
        api_key: Some("test-key".to_owned()),
        access_token: None,
        refresh_token: None,
        token_expires_at: None,
    }
}

/// Runs `input` and waits until every Trial has finished.
pub(crate) async fn run_input(app: &Router, experiment: &str, body: Value) -> Value {
    let (status, queued) = send(
        app,
        Method::POST,
        &format!("/api/experiments/{experiment}/trials"),
        body,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{queued}");
    let input = queued["input"]["id"].as_str().expect("input id").to_owned();
    let uri = format!("/api/experiments/{experiment}/inputs/{input}");
    wait_until("trials to finish", || async {
        let (_, view) = send(app, Method::GET, &uri, Value::Null).await;
        let trials = view["trials"].as_array()?;
        trials
            .iter()
            .all(|t| {
                ["completed", "failed", "stopped"].contains(&t["status"].as_str().unwrap_or(""))
            })
            .then_some(view)
    })
    .await
}

async fn spans(pool: &sqlx::SqlitePool, trace_id: &str) -> Vec<Value> {
    sqlx::query(
        "SELECT kind, name, model, status, attributes_json, output_excerpt FROM trace_spans WHERE trace_id = ? ORDER BY started_at",
    )
    .bind(trace_id)
    .fetch_all(pool)
    .await
    .expect("spans")
    .iter()
    .map(|row| {
        let attributes: Option<String> = row.get("attributes_json");
        json!({
            "kind": row.get::<String, _>("kind"),
            "name": row.get::<String, _>("name"),
            "model": row.get::<Option<String>, _>("model"),
            "status": row.get::<String, _>("status"),
            "attributes": attributes.and_then(|a| serde_json::from_str::<Value>(&a).ok()),
            "output": row.get::<Option<String>, _>("output_excerpt"),
        })
    })
    .collect()
}

/// Spans of a finished Trial, once the root has closed.
async fn trial_spans(pool: &sqlx::SqlitePool, trial: &Value) -> Vec<Value> {
    let trace = trial["traceId"].as_str().expect("trace id");
    wait_until("trial spans", || async {
        let spans = spans(pool, trace).await;
        spans
            .iter()
            .any(|s| s["name"] == "trial" && s["status"] != "running")
            .then_some(spans)
    })
    .await
}

fn assert_ids(spans: &[Value], trial: &Value) {
    for span in spans {
        let attributes = &span["attributes"];
        assert_eq!(attributes["experiment_id"], trial["experimentId"], "{span}");
        assert_eq!(attributes["variant_id"], trial["variantId"], "{span}");
        assert_eq!(attributes["trial_id"], trial["id"], "{span}");
    }
}

pub(crate) async fn tool_results(pool: &sqlx::SqlitePool, conversation: &str) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT content FROM messages WHERE conversation_id = ? AND role = 'tool' ORDER BY created_at",
    )
    .bind(conversation)
    .fetch_all(pool)
    .await
    .expect("tool messages")
}

async fn create_variant(app: &Router, experiment: &str, name: &str, profile: &str) -> String {
    let (status, saved) = send(
        app,
        Method::POST,
        &format!("/api/experiments/{experiment}/variants"),
        json!({"name": name, "spec": {
            "profileId": profile,
            "tools": ["write", "read", "web_fetch", "bash", "agent_inbox", "message"],
        }}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    saved["variant"]["id"]
        .as_str()
        .expect("variant id")
        .to_owned()
}

#[tokio::test]
async fn trials_run_isolated_cached_and_capped() {
    let home = tempfile::tempdir().expect("temp home");
    let project_dir = tempfile::tempdir().expect("project dir");
    std::fs::write(project_dir.path().join("README.md"), "real project\n").expect("seed project");
    for args in [
        &["init", "-q"][..],
        &["add", "-A"],
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "commit",
            "-qm",
            "base",
        ],
    ] {
        let mut git = std::process::Command::new("git");
        for var in [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_INDEX_FILE",
            "GIT_COMMON_DIR",
            "GIT_OBJECT_DIRECTORY",
            "GIT_PREFIX",
        ] {
            git.env_remove(var);
        }
        assert!(git
            .current_dir(project_dir.path())
            .args(args)
            .status()
            .expect("git")
            .success());
    }
    let marker = project_dir.path().join("bash-ran");

    let mock: Shared = Arc::default();
    let base = serve(
        Router::new()
            .route("/v1/chat/completions", post(completions))
            .route("/page", get(page))
            .with_state(mock.clone()),
    )
    .await;
    *mock.base.lock().unwrap() = base.replace("127.0.0.1", "localhost");
    *mock.marker.lock().unwrap() = marker.display().to_string();

    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("init home");
    let mut config =
        AppConfig::load_from_path(&home.path().join("config.toml")).expect("default config");
    config.profiles = vec![
        profile("mock-a", MODEL_A, &base),
        profile("mock-b", MODEL_B, &base),
    ];
    config.background_model = Some(rushdino_common::config::BackgroundModel::new(
        "mock-a".to_owned(),
        MODEL_A.to_owned(),
    ));
    config.knowledge_graph.enabled = false;
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert("mock-a".to_owned(), secret());
    credentials.profiles.insert("mock-b".to_owned(), secret());
    let app = support::build_test_app(home.path(), config, credentials).await;
    let pool = open_db(home.path()).await;
    let mut artifact = serde_json::Map::new();

    let (status, project) = send(
        &app,
        Method::POST,
        "/api/projects",
        json!({"name": "Trial fixture", "path": project_dir.path().display().to_string()}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{project}");
    let project_id = project["id"].as_str().expect("project id").to_owned();
    let (status, experiment) = send(
        &app,
        Method::POST,
        "/api/experiments",
        json!({"name": "Models"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let exp = experiment["id"].as_str().expect("experiment id").to_owned();
    let a = create_variant(&app, &exp, "A", "mock-a").await;
    let b = create_variant(&app, &exp, "B", "mock-b").await;

    // One input, two Variants, two mock models.
    let view = run_input(
        &app,
        &exp,
        json!({"input": "phase1: compare", "repeats": 1, "projectId": project_id}),
    )
    .await;
    let trials = view["trials"].as_array().expect("trials").clone();
    assert_eq!(trials.len(), 2, "{view}");
    let mut phase1 = Vec::new();
    for trial in &trials {
        assert_eq!(trial["status"], "completed", "{trial}");
        let (model, who) = if trial["variantId"] == a.as_str() {
            (MODEL_A, "A")
        } else {
            assert_eq!(trial["variantId"], b.as_str());
            (MODEL_B, "B")
        };
        assert_eq!(trial["output"], format!("done by {model}"));
        let spans = trial_spans(&pool, trial).await;
        assert_ids(&spans, trial);
        let turns: Vec<&Value> = spans
            .iter()
            .filter(|s| s["kind"] == "llm_call" && s["attributes"]["purpose"] != "web_fetch")
            .collect();
        assert_eq!(turns.len(), 2, "{spans:?}");
        assert!(turns.iter().all(|s| s["model"] == model), "{spans:?}");

        let trial_id = trial["id"].as_str().expect("trial id");
        let (status, diff) = send(
            &app,
            Method::GET,
            &format!("/api/experiments/{exp}/trials/{trial_id}/diff"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{diff}");
        let changes = diff["changes"].as_array().expect("changes");
        assert_eq!(changes.len(), 1, "{diff}");
        assert_eq!(changes[0]["path"], "notes.md");
        assert_eq!(changes[0]["kind"], "added");
        let blob = home
            .path()
            .join("trials")
            .join(trial_id)
            .join("artifact/blobs")
            .join(changes[0]["result"]["digest"].as_str().expect("digest"));
        assert_eq!(
            std::fs::read_to_string(blob).expect("trial write"),
            format!("from {who}")
        );
        phase1.push(json!({"trial": trial, "spans": spans}));
    }
    assert!(!project_dir.path().join("notes.md").exists());
    assert!(!marker.exists(), "bash ran inside a trial");

    let trial_a = trials
        .iter()
        .find(|t| t["variantId"] == a.as_str())
        .unwrap();
    let trial_b = trials
        .iter()
        .find(|t| t["variantId"] == b.as_str())
        .unwrap();
    let results_a = tool_results(&pool, trial_a["conversationId"].as_str().unwrap()).await;
    let results_b = tool_results(&pool, trial_b["conversationId"].as_str().unwrap()).await;
    assert!(
        results_a.iter().any(|r| if cfg!(target_os = "macos") {
            r.starts_with("status:") && r.contains("Operation not permitted")
        } else {
            r == "bash: not available in a trial"
        }),
        "{results_a:?}"
    );
    assert!(
        results_a
            .iter()
            .any(|r| r == "agent_inbox: not available in a trial"),
        "{results_a:?}"
    );
    let inbox: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM agent_messages")
        .fetch_one(&pool)
        .await
        .expect("inbox count");
    assert_eq!(inbox, 0);
    assert!(!home
        .path()
        .join("agents/software-engineer/workspace")
        .exists());

    let fetched = |results: &[String]| {
        results
            .iter()
            .find(|r| r.contains("Summary: the trial fact is 42."))
            .cloned()
            .expect("web_fetch result")
    };
    assert_eq!(fetched(&results_a), fetched(&results_b));
    assert_eq!(mock.page_hits.load(Ordering::SeqCst), 1);
    let summaries: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM trace_spans WHERE kind = 'llm_call' AND json_extract(attributes_json, '$.purpose') = 'web_fetch' AND json_extract(attributes_json, '$.trial_id') IS NOT NULL",
    )
    .fetch_one(&pool)
    .await
    .expect("summary spans");
    assert_eq!(summaries, 1);
    let origins: Vec<String> =
        sqlx::query_scalar("SELECT DISTINCT origin FROM spend_ledger ORDER BY origin")
            .fetch_all(&pool)
            .await
            .expect("origins");
    assert_eq!(origins, vec!["experiment"]);
    let desktop: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM messages WHERE conversation_id = 'desktop'")
            .fetch_one(&pool)
            .await
            .expect("desktop messages");
    assert_eq!(desktop, 0);
    artifact.insert("phase1".into(), json!(phase1));

    // Experiment cap: one more call's worth of room, Trials one at a time.
    let spent: f64 = sqlx::query_scalar(
        "SELECT SUM(actual_cost_micro_usd) FROM spend_ledger WHERE origin = 'experiment'",
    )
    .fetch_one(&pool)
    .await
    .map(|micros: i64| micros as f64 / 1_000_000.0)
    .expect("experiment spend");
    let (status, _) = send(
        &app,
        Method::PATCH,
        "/api/config",
        json!({"experiments": {"daily_usd": spent + 0.001, "max_parallel": 1}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let calls_before = mock.calls.lock().unwrap().len();
    let view = run_input(&app, &exp, json!({"input": "phase2: short", "repeats": 2})).await;
    let trials = view["trials"].as_array().expect("trials").clone();
    assert_eq!(trials.len(), 4);
    let completed: Vec<&Value> = trials
        .iter()
        .filter(|t| t["status"] == "completed")
        .collect();
    assert_eq!(completed.len(), 1, "{view}");
    assert_eq!(mock.calls.lock().unwrap().len(), calls_before + 1);
    let mut phase2 = Vec::new();
    for trial in trials.iter().filter(|t| t["status"] == "stopped") {
        assert_eq!(trial["error"], "experiment_cap", "{trial}");
        let spans = trial_spans(&pool, trial).await;
        assert_ids(&spans, trial);
        assert!(
            spans.iter().any(|s| s["kind"] == "control"
                && s["name"] == "trial_stopped"
                && s["attributes"]["reason"] == "experiment_cap"),
            "{spans:?}"
        );
        phase2.push(json!({"trial": trial, "spans": spans}));
    }
    artifact.insert("phase2".into(), json!(phase2));

    // Global cap: below today's spend, with room left under the experiment cap.
    let (status, _) = send(
        &app,
        Method::PATCH,
        "/api/config",
        json!({"experiments": {"daily_usd": 100.0}, "limits": {"daily_usd_global": 0.001}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let calls_before = mock.calls.lock().unwrap().len();
    let view = run_input(
        &app,
        &exp,
        json!({"input": "phase3: short", "repeats": 1, "variantIds": [a]}),
    )
    .await;
    let trial = &view["trials"][0];
    assert_eq!(trial["status"], "stopped", "{view}");
    assert_eq!(trial["error"], "global_cap");
    assert_eq!(mock.calls.lock().unwrap().len(), calls_before);
    let spans = trial_spans(&pool, trial).await;
    assert!(
        spans
            .iter()
            .any(|s| s["kind"] == "control" && s["attributes"]["reason"] == "global_cap"),
        "{spans:?}"
    );
    artifact.insert("phase3".into(), json!({"trial": trial, "spans": spans}));
    artifact.insert(
        "pageHits".into(),
        json!(mock.page_hits.load(Ordering::SeqCst)),
    );

    write_artifact("experiment_trials.json", &Value::Object(artifact));
}
