//! P1-A2 traces for autonomous work and span retention.
//!
//! - A two-node schema 4 script Workflow whose second script outlives its
//!   timeout records workflow_run → node_attempt, classifies the failing
//!   attempt, and the workflow_run points at it. Workflow node payloads expose
//!   the traceId.
//! - A cron trigger is exactly one trace root, labelled with the cron job,
//!   with the turn's LLM call under it.
//! - Retention rolls seeded old spans into daily aggregates, deletes old
//!   unpinned spans, keeps pinned ones, and a second run changes nothing.
//!
//! Failure modes this guards:
//! - a failed attempt is unclassified or the workflow_run never closes;
//! - a cron agent turn records a second, unlabelled chat root;
//! - rollup double counts pinned spans or partially deleted days;
//! - NULL project/agent keys defeat the aggregate primary key.
//!
//! - A Workflow Run started by a cron job carries that job, so filtering traces
//!   by the cron job returns both the trigger root and the Workflow run root.
//! - A delegation is a child span of the delegating turn, with the
//!   delegate's LLM call under it.
//!
//! Writes `trace_workflow_run.json`, `trace_cron.json`, `trace_cron_workflow.json`,
//! `trace_delegation.json`, and `trace_retention.json` to `$CARGO_TARGET_TMPDIR`.
use crate::support;
use crate::support::{
    server::write_artifact,
    signed,
    signed::serve,
    two_part_workflow::{enable_scripts, script_graph, script_node},
};

use std::{path::Path, time::Duration};

use axum::{
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use chrono::{Duration as ChronoDuration, Utc};
use futures::{SinkExt, StreamExt};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use sqlx::Row;
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, Message},
};

const MODEL: &str = "gpt-6-astra";
pub(crate) const SECRET: &str = "trace-autonomous-secret";

pub(crate) use crate::support::text_of;

fn note_graph() -> Value {
    script_graph(
        "Write a nightly note",
        &["Part C is written"],
        vec![script_node("c", &[], "Part C: the night.", 60)],
    )
}

/// Part A returns; part B loops past its one-second timeout.
fn workflow_graph() -> Value {
    let mut late = script_node("b", &["a"], "Part B: too late.", 1);
    late["script"]["source"] = json!("for (;;) {}");
    script_graph(
        "Write a two-part note",
        &["Part A is written", "Part B is written"],
        vec![script_node("a", &[], "Part A: the opening.", 60), late],
    )
}

/// Creates a Project and an approved fixed Workflow for Task admission.
async fn create_workflow(
    client: &reqwest::Client,
    base: &str,
    home: &Path,
    graph: Value,
) -> (String, String) {
    let workspace = home.join(format!("project-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&workspace).expect("project workspace");
    let project = post_json(
        client,
        format!("{base}/api/projects"),
        json!({"name": "Traces", "path": workspace}),
    )
    .await;
    let project_id = project["id"].as_str().expect("project id").to_owned();
    let process = post_json(
        client,
        format!("{base}/api/processes"),
        json!({
            "expectedVersion": 0, "name": format!("Trace {}", uuid::Uuid::new_v4()),
            "purpose": "Exercise trace lineage", "instructions": "Run the approved graph",
            "completionCriteria": graph["criteria"], "enabled": true, "maxNodes": 4,
            "mode": "fixed", "validator": graph["validator"], "graph": graph
        }),
    )
    .await;
    let process_id = process["id"].as_str().expect("process id").to_owned();
    let approved = post_json(
        client,
        format!("{base}/api/processes/{process_id}/approve"),
        json!({"expectedVersion": 1}),
    )
    .await;
    assert_eq!(approved["reviewState"], "approved", "{approved}");
    (project_id, process_id)
}

async fn task_workflow(client: &reqwest::Client, base: &str, task_id: &str) -> String {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let task = get(client, format!("{base}/api/tasks/{task_id}")).await;
            if let Some(id) = task["phases"][0]["workflowId"].as_str() {
                let url = format!("{base}/api/workflows/{id}");
                let response = client
                    .get(&url)
                    .header(
                        "authorization",
                        signed::authorization(SECRET, "GET", &signed::path_of(&url), b""),
                    )
                    .send()
                    .await
                    .expect("GET workflow");
                if response.status().is_success() {
                    return id.to_owned();
                }
                assert_eq!(
                    response.status(),
                    reqwest::StatusCode::NOT_FOUND,
                    "GET {url}"
                );
            }
            assert_ne!(task["state"], "needs_attention", "{task}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("Task Workflow is created")
}

pub(crate) fn sse(delta: Value) -> Response {
    let usage = json!({
        "id": "x", "object": "chat.completion.chunk", "choices": [],
        "usage": {"prompt_tokens": 900, "completion_tokens": 40, "total_tokens": 940},
    });
    format!("data: {delta}\n\ndata: {usage}\n\ndata: [DONE]\n\n").into_response()
}

pub(crate) fn text(content: &str) -> Response {
    sse(json!({
        "id": "x", "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"content": content}, "finish_reason": "stop"}],
    }))
}

async fn mock_completions(Json(body): Json<Value>) -> Response {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let system = messages.first().map(text_of).unwrap_or_default();
    let last = messages.last().cloned().unwrap_or_default();
    let last_user = messages
        .iter()
        .rev()
        .find(|m| m["role"] == "user")
        .map(text_of)
        .unwrap_or_default();
    if system.contains("You scout facts for the team.") {
        return text("scouted: three facts");
    }
    if last["role"] == "tool" {
        return text("Workflow drafted.");
    }
    if last_user.contains("delegate please") {
        return tool_call(
            "delegate",
            json!({"agent_name": "scout", "task": "Find three facts"}),
        );
    }
    text("cron done")
}

pub(crate) fn tool_call(name: &str, arguments: Value) -> Response {
    sse(json!({
        "id": "x", "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"tool_calls": [{
            "index": 0, "id": format!("call_{name}"), "type": "function",
            "function": {"name": name, "arguments": arguments.to_string()},
        }]}, "finish_reason": "tool_calls"}],
    }))
}

pub(crate) async fn get(client: &reqwest::Client, url: String) -> Value {
    let response = client
        .get(&url)
        .header(
            "authorization",
            signed::authorization(SECRET, "GET", &signed::path_of(&url), b""),
        )
        .send()
        .await
        .expect("GET");
    assert!(
        response.status().is_success(),
        "GET {url}: {}",
        response.status()
    );
    response.json().await.expect("JSON body")
}

pub(crate) async fn post_json(client: &reqwest::Client, url: String, body: Value) -> Value {
    let bytes = serde_json::to_vec(&body).expect("serialize body");
    let response = client
        .post(&url)
        .header("content-type", "application/json")
        .header(
            "authorization",
            signed::authorization(SECRET, "POST", &signed::path_of(&url), &bytes),
        )
        .body(bytes)
        .send()
        .await
        .expect("POST");
    let status = response.status();
    let body: Value = response.json().await.unwrap_or(Value::Null);
    assert!(status.is_success(), "{url}: {status} {body}");
    body
}

pub(crate) async fn turn(base: &str, message: &str) {
    let ws_url = base.replacen("http://", "ws://", 1) + "/api/ws/chat";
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
                Some("assistant_message") if payload.get("workflow_id").is_none() => return,
                Some("error") => panic!("chat failed: {payload}"),
                _ => {}
            }
        }
        panic!("socket closed before the reply");
    })
    .await
    .expect("reply within timeout");
    let _ = socket.close(None).await;
}

async fn start_app(home: &Path) -> String {
    start_app_configured(
        home,
        Router::new().merge(crate::support::responses_mock::routes(post(
            mock_completions,
        ))),
        enable_scripts,
    )
    .await
}

pub(crate) async fn start_app_with(home: &Path, mock: Router) -> String {
    start_app_configured(home, mock, |_| {}).await
}

async fn start_app_configured(
    home: &Path,
    mock: Router,
    configure: impl FnOnce(&mut AppConfig),
) -> String {
    let mock = serve(mock).await;
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("create home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    config.profiles = vec![ProviderProfile {
        id: "trace-mock".to_owned(),
        name: "trace-mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some(format!("{mock}/v1")),
    }];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "trace-mock".to_owned(),
        model: "gpt-4o".to_owned(),
    });
    configure(&mut config);
    let mut credentials = CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        ..Default::default()
    };
    credentials.profiles.insert(
        "trace-mock".to_owned(),
        ProfileSecrets {
            api_key: Some("test-key".to_owned()),
            access_token: None,
            refresh_token: None,
            token_expires_at: None,
        },
    );
    serve(support::build_test_app(home, config, credentials).await).await
}

pub(crate) fn children_of(node: &Value) -> Vec<&Value> {
    node["children"]
        .as_array()
        .map(|items| items.iter().collect())
        .unwrap_or_default()
}

#[tokio::test]
async fn workflow_run_trace_classifies_timed_out_attempt_and_points_parent_at_it() {
    let home = tempfile::tempdir().expect("temp home");
    let base = start_app(home.path()).await;
    let client = reqwest::Client::new();

    let graph = workflow_graph();
    let (project, process) = create_workflow(&client, &base, home.path(), graph.clone()).await;
    let task = post_json(
        &client,
        format!("{base}/api/tasks"),
        json!({
            "commandId": "trace-create", "expectedVersion": 0,
            "title": "Trace timeout", "request": "Run the approved graph",
            "criteria": graph["criteria"], "projectId": project, "workflowSelection": "pinned",
            "preferredProcessId": process
        }),
    )
    .await;
    let task_id = task["id"].as_str().expect("task id");
    post_json(
        &client,
        format!("{base}/api/tasks/{task_id}/commands"),
        json!({"action": "start", "commandId": "trace-start", "expectedVersion": 0}),
    )
    .await;
    let workflow = task_workflow(&client, &base, task_id).await;

    let detail = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let detail = get(&client, format!("{base}/api/workflows/{workflow}")).await;
            if matches!(detail["state"].as_str(), Some("failed" | "unknown")) {
                return detail;
            }
            assert_ne!(detail["state"], "completed", "{detail}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("workflow settles");
    let trace_id = detail["traceId"]
        .as_str()
        .expect("workflow traceId")
        .to_owned();
    for attempt in detail["attempts"].as_array().expect("attempts") {
        assert_eq!(attempt["traceId"], trace_id, "{attempt}");
    }

    let tree = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let trace = get(&client, format!("{base}/api/traces/{trace_id}")).await;
            if trace["root"]["span"]["status"] != "running" {
                return trace;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .expect("workflow run span closes");

    let root = &tree["root"];
    assert_eq!(root["span"]["kind"], "workflow_run", "{root}");
    assert_eq!(root["span"]["workflowId"], workflow, "{root}");
    assert_eq!(root["span"]["status"], "error", "{root}");
    assert_eq!(root["span"]["failureClass"], "timeout", "{root}");
    assert!(
        root["span"]["durationMs"].as_i64().unwrap_or(0) > 0,
        "{root}"
    );

    let attempts = children_of(root);
    assert_eq!(attempts.len(), 2, "{root}");
    let by_node = |id: &str| {
        attempts
            .iter()
            .find(|a| a["span"]["name"] == id)
            .copied()
            .unwrap_or_else(|| panic!("attempt for node {id}: {root}"))
    };
    let ok_attempt = by_node("a");
    assert_eq!(ok_attempt["span"]["kind"], "node_attempt");
    assert_eq!(ok_attempt["span"]["status"], "ok", "{ok_attempt}");

    let failed = by_node("b");
    assert_eq!(failed["span"]["kind"], "node_attempt");
    assert_eq!(failed["span"]["status"], "error", "{failed}");
    assert_eq!(failed["span"]["failureClass"], "timeout", "{failed}");
    assert_eq!(
        root["span"]["attributes"]["causedBySpanId"], failed["span"]["spanId"],
        "{root}"
    );
    assert_eq!(failed["span"]["nodeAttemptId"], failed["span"]["spanId"]);

    write_artifact(
        "trace_workflow_run.json",
        &json!({"workflowId": workflow, "traceId": trace_id, "workflow": detail, "trace": tree}),
    );
}

#[tokio::test]
async fn cron_trigger_is_its_own_labelled_trace_root() {
    let home = tempfile::tempdir().expect("temp home");
    let base = start_app(home.path()).await;
    let client = reqwest::Client::new();

    let cron = post_json(
        &client,
        format!("{base}/api/cron"),
        json!({
            "name": "Nightly digest",
            "schedule": {"kind": "every", "interval_seconds": 3600},
            "target": {"kind": "agent_turn", "message": "cron ping", "title": "Nightly digest"},
            "enabled": true
        }),
    )
    .await;
    let cron_id = cron["id"].as_str().expect("cron id").to_owned();
    post_json(&client, format!("{base}/api/cron/{cron_id}/run"), json!({})).await;

    let runs = get(&client, format!("{base}/api/cron/{cron_id}/runs")).await;
    let run_ids: Vec<String> = runs
        .as_array()
        .or_else(|| runs["runs"].as_array())
        .or_else(|| runs["items"].as_array())
        .expect("cron runs")
        .iter()
        .filter_map(|run| run["id"].as_str().map(str::to_owned))
        .collect();
    assert!(!run_ids.is_empty(), "{runs}");

    let list = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let list = get(&client, format!("{base}/api/traces?limit=50")).await;
            let settled = list["items"]
                .as_array()
                .is_some_and(|items| items.iter().all(|item| item["status"] != "running"));
            if list["total"].as_i64().unwrap_or(0) >= run_ids.len() as i64 && settled {
                return list;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .expect("cron trace appears");

    let items = list["items"].as_array().expect("items");
    assert_eq!(items.len(), run_ids.len(), "one root per cron run: {list}");
    let root = &items[0];
    assert_eq!(root["kind"], "request", "{root}");
    assert_eq!(root["name"], "cron: Nightly digest", "{root}");
    assert_eq!(root["cronJobId"], cron_id, "{root}");
    assert_eq!(root["status"], "ok", "{root}");

    let filtered = get(
        &client,
        format!("{base}/api/traces?cronJobId={cron_id}&limit=50"),
    )
    .await;
    assert_eq!(filtered["total"], list["total"], "{filtered}");

    let trace_id = root["traceId"].as_str().expect("traceId");
    let tree = get(&client, format!("{base}/api/traces/{trace_id}")).await;
    let span = &tree["root"]["span"];
    assert_eq!(
        span["attributes"]["cronJobName"], "Nightly digest",
        "{span}"
    );
    assert!(
        run_ids
            .iter()
            .any(|id| span["attributes"]["cronRunId"] == *id),
        "{span}"
    );
    let calls = children_of(&tree["root"]);
    assert!(
        calls
            .iter()
            .any(|c| c["span"]["kind"] == "llm_call" && c["span"]["cronJobId"] == cron_id),
        "{tree}"
    );

    write_artifact(
        "trace_cron.json",
        &json!({"cronJobId": cron_id, "runs": run_ids, "roots": list, "trace": tree}),
    );
}

#[tokio::test]
async fn delegation_is_a_child_span_of_the_delegating_turn() {
    let home = tempfile::tempdir().expect("temp home");
    let base = start_app(home.path()).await;
    let client = reqwest::Client::new();
    post_json(
        &client,
        format!("{base}/api/agents"),
        json!({
            "name": "scout",
            "description": "Finds facts",
            "systemPrompt": "You scout facts for the team."
        }),
    )
    .await;

    turn(&base, "delegate please").await;

    let tree = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let list = get(
                &client,
                format!("{base}/api/traces?conversationId=desktop&limit=5"),
            )
            .await;
            if let Some(root) = list["items"].as_array().and_then(|items| items.first()) {
                if root["status"] != "running" {
                    let trace_id = root["traceId"].as_str().expect("traceId");
                    let tree = get(&client, format!("{base}/api/traces/{trace_id}")).await;
                    if tree["root"]["span"]["outputExcerpt"].is_string() {
                        return tree;
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .expect("turn trace closes");

    let root = &tree["root"];
    assert_eq!(root["span"]["kind"], "request", "{root}");
    let children = children_of(root);
    let delegation = children
        .iter()
        .find(|child| child["span"]["kind"] == "delegation")
        .unwrap_or_else(|| panic!("delegation span under the turn: {root}"));
    assert_eq!(delegation["span"]["name"], "scout", "{delegation}");
    assert_eq!(delegation["span"]["agentId"], "scout", "{delegation}");
    assert_eq!(delegation["span"]["status"], "ok", "{delegation}");
    assert_eq!(delegation["span"]["inputExcerpt"], "Find three facts");
    let calls = children_of(delegation);
    assert_eq!(calls.len(), 1, "{delegation}");
    assert_eq!(calls[0]["span"]["kind"], "llm_call");
    assert_eq!(calls[0]["span"]["agentId"], "scout");
    assert!(root["span"]["epochId"].is_string(), "{root}");
    assert_eq!(
        delegation["span"]["epochId"], root["span"]["epochId"],
        "the delegate's prompt comes from the turn's Epoch: {delegation}"
    );
    assert_eq!(calls[0]["span"]["epochId"], root["span"]["epochId"]);
    assert_eq!(calls[0]["span"]["outputExcerpt"], "scouted: three facts");
    assert!(
        children.iter().any(
            |child| child["span"]["kind"] == "tool_call" && child["span"]["name"] == "delegate"
        ),
        "{root}"
    );

    write_artifact("trace_delegation.json", &json!({"trace": tree}));
}

#[tokio::test]
async fn cron_started_workflow_run_is_found_by_its_cron_job() {
    let home = tempfile::tempdir().expect("temp home");
    let base = start_app(home.path()).await;
    let client = reqwest::Client::new();

    let graph = note_graph();
    let (project, process) = create_workflow(&client, &base, home.path(), graph.clone()).await;
    let cron = post_json(
        &client,
        format!("{base}/api/cron"),
        json!({
            "name": "Nightly note",
            "schedule": {"kind": "every", "interval_seconds": 3600},
            "target": {"kind": "task", "project_id": project, "title": "Nightly note",
                "request": "Run the approved graph", "criteria": graph["criteria"], "workflow_id": process},
            "enabled": true
        }),
    )
    .await;
    let cron_id = cron["id"].as_str().expect("cron id").to_owned();
    let triggered = post_json(&client, format!("{base}/api/cron/{cron_id}/run"), json!({})).await;
    let task_id = triggered["taskId"]
        .as_str()
        .unwrap_or_else(|| panic!("scheduled task id: {triggered}"));
    let workflow = task_workflow(&client, &base, task_id).await;

    let list = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let list = get(
                &client,
                format!("{base}/api/traces?cronJobId={cron_id}&limit=10"),
            )
            .await;
            if list["items"]
                .as_array()
                .is_some_and(|items| items.len() >= 2)
            {
                return list;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .expect("cron and workflow run roots appear");

    let items = list["items"].as_array().expect("items");
    assert_eq!(items.len(), 2, "cron root plus workflow run root: {list}");
    let cron_root = items
        .iter()
        .find(|item| item["kind"] == "request")
        .unwrap_or_else(|| panic!("cron root: {list}"));
    let run_root = items
        .iter()
        .find(|item| item["kind"] == "workflow_run")
        .unwrap_or_else(|| panic!("workflow run root: {list}"));
    assert_eq!(cron_root["name"], "cron: Nightly note", "{cron_root}");
    assert_eq!(run_root["name"], "cron: Nightly note", "{run_root}");
    assert_eq!(run_root["cronJobId"], cron_id, "{run_root}");
    assert_eq!(run_root["workflowId"], workflow, "{run_root}");

    let cron_trace = get(
        &client,
        format!(
            "{base}/api/traces/{}",
            cron_root["traceId"].as_str().unwrap()
        ),
    )
    .await;
    let run_trace = get(
        &client,
        format!(
            "{base}/api/traces/{}",
            run_root["traceId"].as_str().unwrap()
        ),
    )
    .await;
    let run_span = &run_trace["root"]["span"];
    assert_eq!(run_span["attributes"]["cronJobName"], "Nightly note");
    assert_eq!(
        run_span["attributes"]["cronRunId"], cron_trace["root"]["span"]["attributes"]["cronRunId"],
        "{run_span}"
    );

    write_artifact(
        "trace_cron_workflow.json",
        &json!({"cronJobId": cron_id, "workflowId": workflow, "roots": list, "workflowRun": run_trace}),
    );
}

#[tokio::test]
async fn scheduled_task_trace_keeps_cron_lineage_before_receipt_is_linked() {
    let home = tempfile::tempdir().expect("temp home");
    let base = start_app(home.path()).await;
    let client = reqwest::Client::new();
    let graph = note_graph();
    let (project, process) = create_workflow(&client, &base, home.path(), graph.clone()).await;
    let target = json!({"kind": "task", "project_id": project, "title": "Pending note",
        "request": "Run the approved graph", "criteria": graph["criteria"], "workflow_id": process});
    let cron = post_json(
        &client,
        format!("{base}/api/cron"),
        json!({"name": "Pending note", "schedule": {"kind": "every", "interval_seconds": 3600},
            "target": target, "enabled": false}),
    )
    .await;
    let cron_id = cron["id"].as_str().expect("cron id");
    let run_id = uuid::Uuid::new_v4().to_string();
    let pool = support::server::open_db(home.path()).await;
    let now = Utc::now().to_rfc3339();
    sqlx::query("INSERT INTO cron_job_runs (id, job_id, status, trigger_kind, started_at, created_at, target_snapshot) VALUES (?, ?, 'running', 'schedule', ?, ?, ?)")
        .bind(&run_id)
        .bind(cron_id)
        .bind(&now)
        .bind(&now)
        .bind(target.to_string())
        .execute(&pool)
        .await
        .expect("insert pending cron receipt");

    let task = post_json(
        &client,
        format!("{base}/api/tasks"),
        json!({"commandId": format!("cron-{run_id}-create"), "expectedVersion": 0,
            "title": "Pending note", "request": "Run the approved graph",
            "criteria": graph["criteria"], "projectId": project, "workflowSelection": "pinned",
            "preferredProcessId": process}),
    )
    .await;
    let task_id = task["id"].as_str().expect("task id");
    post_json(
        &client,
        format!("{base}/api/tasks/{task_id}/commands"),
        json!({"action": "start", "commandId": format!("cron-{run_id}-start"), "expectedVersion": 0}),
    )
    .await;
    let workflow = task_workflow(&client, &base, task_id).await;
    let list = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let list = get(
                &client,
                format!("{base}/api/traces?cronJobId={cron_id}&limit=10"),
            )
            .await;
            if list["items"]
                .as_array()
                .is_some_and(|items| items.iter().any(|item| item["workflowId"] == workflow))
            {
                return list;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("scheduled Workflow trace appears under cron job");
    let root = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["workflowId"] == workflow)
        .expect("workflow root");
    assert_eq!(root["kind"], "workflow_run", "{root}");
    assert_eq!(root["cronJobId"], cron_id, "{root}");
    let trace = get(
        &client,
        format!("{base}/api/traces/{}", root["traceId"].as_str().unwrap()),
    )
    .await;
    assert_eq!(
        trace["root"]["span"]["attributes"]["cronRunId"], run_id,
        "{trace}"
    );
    let linked: Option<String> =
        sqlx::query_scalar("SELECT task_id FROM cron_job_runs WHERE id = ?")
            .bind(&run_id)
            .fetch_one(&pool)
            .await
            .expect("read pending receipt");
    assert!(linked.is_none(), "receipt linked before trace was observed");
    write_artifact(
        "trace_cron_pending_task.json",
        &json!({"receiptRunId": run_id, "taskId": task_id, "workflowId": workflow, "trace": trace}),
    );
}

struct Seed<'a> {
    span_id: &'a str,
    day: chrono::NaiveDate,
    kind: &'a str,
    status: &'a str,
    failure_class: Option<&'a str>,
    agent_id: Option<&'a str>,
    tokens: (i64, i64, i64),
    cost: i64,
    duration_ms: i64,
    pinned: bool,
}

async fn seed(pool: &sqlx::SqlitePool, seed: Seed<'_>) {
    let started = format!("{}T12:00:00+00:00", seed.day);
    sqlx::query(
        "INSERT INTO trace_spans (span_id, trace_id, parent_span_id, kind, name, status, failure_class, \
         agent_id, model, retention_pin, prompt_tokens, completion_tokens, cache_read_tokens, \
         cost_micro_usd, duration_ms, started_at, ended_at, created_at) \
         VALUES (?1, ?2, NULL, ?3, ?3, ?4, ?5, ?6, 'gpt-6-astra', ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?13, ?13)",
    )
    .bind(seed.span_id)
    .bind(format!("trace-{}", seed.span_id))
    .bind(seed.kind)
    .bind(seed.status)
    .bind(seed.failure_class)
    .bind(seed.agent_id)
    .bind(i64::from(seed.pinned))
    .bind(seed.tokens.0)
    .bind(seed.tokens.1)
    .bind(seed.tokens.2)
    .bind(seed.cost)
    .bind(seed.duration_ms)
    .bind(started)
    .execute(pool)
    .await
    .expect("seed span");
}

async fn aggregates(pool: &sqlx::SqlitePool) -> Vec<Value> {
    sqlx::query("SELECT * FROM trace_daily_aggregates ORDER BY day, agent_id, kind")
        .fetch_all(pool)
        .await
        .expect("aggregates")
        .iter()
        .map(|row| {
            json!({
                "day": row.get::<String, _>("day"),
                "projectId": row.get::<String, _>("project_id"),
                "agentId": row.get::<String, _>("agent_id"),
                "model": row.get::<String, _>("model"),
                "kind": row.get::<String, _>("kind"),
                "spanCount": row.get::<i64, _>("span_count"),
                "failureCount": row.get::<i64, _>("failure_count"),
                "failuresByClass": serde_json::from_str::<Value>(&row.get::<String, _>("failures_by_class_json")).unwrap(),
                "promptTokens": row.get::<i64, _>("prompt_tokens"),
                "completionTokens": row.get::<i64, _>("completion_tokens"),
                "cacheReadTokens": row.get::<i64, _>("cache_read_tokens"),
                "costMicroUsd": row.get::<i64, _>("cost_micro_usd"),
                "p50": row.get::<Option<i64>, _>("latency_p50_ms"),
                "p95": row.get::<Option<i64>, _>("latency_p95_ms"),
                "p99": row.get::<Option<i64>, _>("latency_p99_ms"),
            })
        })
        .collect()
}

async fn span_ids(pool: &sqlx::SqlitePool) -> Vec<String> {
    sqlx::query_scalar("SELECT span_id FROM trace_spans ORDER BY span_id")
        .fetch_all(pool)
        .await
        .expect("span ids")
}

#[tokio::test]
async fn retention_rolls_up_old_spans_and_keeps_pinned_ones() {
    let home = tempfile::tempdir().expect("temp home");
    let pool = rushdino_common::db::init_pool(&home.path().join("trace.db"))
        .await
        .expect("pool");
    rushdino_common::db::run_migrations(&pool)
        .await
        .expect("migrations");

    let now = Utc::now();
    let old = (now - ChronoDuration::days(40)).date_naive();
    let recent = (now - ChronoDuration::days(2)).date_naive();
    let today = now.date_naive();
    let base = Seed {
        span_id: "",
        day: old,
        kind: "llm_call",
        status: "ok",
        failure_class: None,
        agent_id: None,
        tokens: (0, 0, 0),
        cost: 0,
        duration_ms: 0,
        pinned: false,
    };
    for (i, duration) in [100, 200, 300, 400].into_iter().enumerate() {
        seed(
            &pool,
            Seed {
                span_id: ["old-llm-1", "old-llm-2", "old-llm-3", "old-llm-4"][i],
                tokens: (1_000, 100, 500),
                cost: 250,
                duration_ms: duration,
                ..base
            },
        )
        .await;
    }
    seed(
        &pool,
        Seed {
            span_id: "old-llm-failed",
            status: "error",
            failure_class: Some("provider_error"),
            duration_ms: 1_000,
            ..base
        },
    )
    .await;
    seed(
        &pool,
        Seed {
            span_id: "old-tool-pinned",
            kind: "tool_call",
            status: "error",
            failure_class: Some("tool_error"),
            agent_id: Some("researcher"),
            duration_ms: 50,
            pinned: true,
            ..base
        },
    )
    .await;
    seed(
        &pool,
        Seed {
            span_id: "recent-attempt",
            day: recent,
            kind: "node_attempt",
            status: "error",
            failure_class: Some("timeout"),
            agent_id: Some("researcher"),
            duration_ms: 60_000,
            ..base
        },
    )
    .await;
    seed(
        &pool,
        Seed {
            span_id: "today-llm",
            day: today,
            tokens: (10, 1, 0),
            duration_ms: 5,
            ..base
        },
    )
    .await;

    let first = rushdino_agent::tracing::retention::run(&pool, 30, now)
        .await
        .expect("retention");
    let after_first = aggregates(&pool).await;
    let remaining = span_ids(&pool).await;

    assert_eq!(first.spans_deleted, 5, "{first:?}");
    assert_eq!(
        remaining,
        vec!["old-tool-pinned", "recent-attempt", "today-llm"],
        "old unpinned spans are gone, pinned and recent remain"
    );
    assert_eq!(after_first.len(), 3, "{after_first:#?}");

    let old_llm = &after_first[0];
    assert_eq!(old_llm["day"], old.to_string());
    assert_eq!(old_llm["kind"], "llm_call");
    assert_eq!(old_llm["agentId"], "");
    assert_eq!(old_llm["projectId"], "");
    assert_eq!(old_llm["model"], MODEL);
    assert_eq!(old_llm["spanCount"], 5);
    assert_eq!(old_llm["failureCount"], 1);
    assert_eq!(old_llm["failuresByClass"], json!({"provider_error": 1}));
    assert_eq!(old_llm["promptTokens"], 4_000);
    assert_eq!(old_llm["completionTokens"], 400);
    assert_eq!(old_llm["cacheReadTokens"], 2_000);
    assert_eq!(old_llm["costMicroUsd"], 1_000);
    assert_eq!(old_llm["p50"], 300);
    assert_eq!(old_llm["p95"], 1_000);
    assert_eq!(old_llm["p99"], 1_000);

    let old_tool = &after_first[1];
    assert_eq!(old_tool["day"], old.to_string());
    assert_eq!(old_tool["agentId"], "researcher");
    assert_eq!(old_tool["kind"], "tool_call");
    assert_eq!(old_tool["failuresByClass"], json!({"tool_error": 1}));

    let recent_attempt = &after_first[2];
    assert_eq!(recent_attempt["day"], recent.to_string());
    assert_eq!(recent_attempt["kind"], "node_attempt");
    assert_eq!(recent_attempt["failuresByClass"], json!({"timeout": 1}));
    assert!(
        after_first
            .iter()
            .all(|row| row["day"] != today.to_string()),
        "today is not complete and must not be rolled up"
    );

    let second = rushdino_agent::tracing::retention::run(&pool, 30, now)
        .await
        .expect("second retention");
    assert_eq!(second.spans_deleted, 0, "{second:?}");
    assert!(second.days_rolled_up.is_empty(), "{second:?}");
    assert_eq!(
        aggregates(&pool).await,
        after_first,
        "rerun must not double count"
    );
    assert_eq!(span_ids(&pool).await, remaining);

    write_artifact(
        "trace_retention.json",
        &json!({
            "now": now.to_rfc3339(),
            "first": {"daysRolledUp": first.days_rolled_up, "spansDeleted": first.spans_deleted},
            "aggregates": after_first,
            "remainingSpans": remaining,
        }),
    );
}
