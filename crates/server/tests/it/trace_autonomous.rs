//! P1-A2 traces for autonomous work and span retention.
//!
//! - A two-node Plan whose second node outlives its timeout records
//!   plan_run → node_attempt → llm_call, classifies the failing attempt, and
//!   the plan_run points at it. Plan node payloads expose the traceId.
//! - A cron trigger is exactly one trace root, labelled with the cron job,
//!   with the turn's LLM call under it.
//! - Retention rolls seeded old spans into daily aggregates, deletes old
//!   unpinned spans, keeps pinned ones, and a second run changes nothing.
//!
//! Failure modes this guards:
//! - node LLM calls bypass tracing, so attempts have no llm_call child;
//! - a failed attempt is unclassified or the plan_run never closes;
//! - a cron agent turn records a second, unlabelled chat root;
//! - rollup double counts pinned spans or partially deleted days;
//! - NULL project/agent keys defeat the aggregate primary key.
//!
//! - A Plan Run started by a cron job carries that job, so filtering traces
//!   by the cron job returns both the trigger root and the Plan run root.
//! - A delegation is a child span of the delegating turn, with the
//!   delegate's LLM call under it.
//!
//! Writes `trace_plan_run.json`, `trace_cron.json`, `trace_cron_plan.json`,
//! `trace_delegation.json`, and `trace_retention.json` to `$CARGO_TARGET_TMPDIR`.
use crate::support;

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
use rushdino_security::auth_hmac::{canonical_message, compute_hmac};
use serde_json::{json, Value};
use sqlx::Row;
use tokio::net::TcpListener;
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, Message},
};

const MODEL: &str = "gpt-6-astra";
const SECRET: &str = "trace-autonomous-secret";

pub(crate) fn text_of(message: &Value) -> String {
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

fn note_graph() -> Value {
    json!({
        "schemaVersion": 2,
        "objective": "Write a nightly note",
        "criteria": ["Part C is written"],
        "maxConcurrency": 1,
        "nodes": [
            {"id": "c", "capability": "agent", "instructions": "Write part C.", "dependsOn": [], "inputs": [], "outputs": ["part-c"], "timeoutSeconds": 60, "maxAttempts": 1}
        ]
    })
}

fn plan_graph() -> Value {
    json!({
        "schemaVersion": 2,
        "objective": "Write a two-part note",
        "criteria": ["Part A is written", "Part B is written"],
        "maxConcurrency": 1,
        "nodes": [
            {"id": "a", "capability": "agent", "instructions": "Write part A.", "dependsOn": [], "inputs": [], "outputs": ["part-a"], "timeoutSeconds": 60, "maxAttempts": 1},
            {"id": "b", "capability": "agent", "instructions": "Write part B.", "dependsOn": ["a"], "inputs": ["part-a"], "outputs": ["part-b"], "timeoutSeconds": 1, "maxAttempts": 1}
        ]
    })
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
    if system.contains("isolated plan node") {
        if last_user.contains("Write part B.") {
            tokio::time::sleep(Duration::from_secs(3)).await;
            return text("Part B: too late.");
        }
        return text("Part A: the opening.");
    }
    if last["role"] == "tool" {
        return text("Plan drafted.");
    }
    if last_user.contains("schedule note") {
        return tool_call("plan", json!({"action": "create", "graph": note_graph()}));
    }
    if last_user.contains("draft plan") {
        return tool_call("plan", json!({"action": "create", "graph": plan_graph()}));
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

pub(crate) async fn serve(app: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
    format!("http://{addr}")
}

pub(crate) fn authorization(method: &str, path: &str, body: &[u8]) -> String {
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

fn path_of(url: &str) -> String {
    let path = url.splitn(4, '/').nth(3).unwrap_or_default();
    format!("/{}", path.split('?').next().unwrap_or_default())
}

pub(crate) async fn get(client: &reqwest::Client, url: String) -> Value {
    let response = client
        .get(&url)
        .header("authorization", authorization("GET", &path_of(&url), b""))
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
            authorization("POST", &path_of(&url), &bytes),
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
                Some("assistant_message") if payload.get("plan_id").is_none() => return,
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
    start_app_with(
        home,
        Router::new().route("/v1/chat/completions", post(mock_completions)),
    )
    .await
}

pub(crate) async fn start_app_with(home: &Path, mock: Router) -> String {
    let mock = serve(mock).await;
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("create home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    config.profiles = vec![ProviderProfile {
        id: "trace-mock".to_owned(),
        name: "trace-mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        default_model: MODEL.to_owned(),
        base_url: Some(format!("{mock}/v1")),
    }];
    config.default_profile_id = Some("trace-mock".to_owned());
    config.security.hmac_auth_enabled = true;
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

pub(crate) fn write_artifact(name: &str, payload: &Value) {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::write(&path, serde_json::to_string_pretty(payload).unwrap()).expect("write artifact");
}

pub(crate) fn children_of(node: &Value) -> Vec<&Value> {
    node["children"]
        .as_array()
        .map(|items| items.iter().collect())
        .unwrap_or_default()
}

#[tokio::test]
async fn plan_run_trace_classifies_timed_out_attempt_and_points_parent_at_it() {
    let home = tempfile::tempdir().expect("temp home");
    let base = start_app(home.path()).await;
    let client = reqwest::Client::new();

    turn(&base, "draft plan").await;
    let plans = get(&client, format!("{base}/api/plans")).await;
    let plan = plans["items"][0]["planId"]
        .as_str()
        .expect("plan id")
        .to_owned();
    post_json(
        &client,
        format!("{base}/api/plans/{plan}/commands"),
        json!({"action": "start", "commandId": "trace-start", "expectedVersion": plans["items"][0]["planVersion"]}),
    )
    .await;

    let detail = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let detail = get(&client, format!("{base}/api/plans/{plan}")).await;
            if matches!(detail["state"].as_str(), Some("failed" | "unknown")) {
                return detail;
            }
            assert_ne!(detail["state"], "completed", "{detail}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("plan settles");
    let trace_id = detail["traceId"].as_str().expect("plan traceId").to_owned();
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
    .expect("plan run span closes");

    let root = &tree["root"];
    assert_eq!(root["span"]["kind"], "plan_run", "{root}");
    assert_eq!(root["span"]["planId"], plan, "{root}");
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
    let ok_calls = children_of(ok_attempt);
    assert_eq!(ok_calls.len(), 1, "{ok_attempt}");
    assert_eq!(ok_calls[0]["span"]["kind"], "llm_call");
    assert_eq!(ok_calls[0]["span"]["status"], "ok");
    assert_eq!(ok_calls[0]["span"]["promptTokens"], 900);

    let failed = by_node("b");
    assert_eq!(failed["span"]["status"], "error", "{failed}");
    assert_eq!(failed["span"]["failureClass"], "timeout", "{failed}");
    let failed_calls = children_of(failed);
    assert_eq!(failed_calls.len(), 1, "{failed}");
    assert_eq!(failed_calls[0]["span"]["kind"], "llm_call");
    assert_eq!(failed_calls[0]["span"]["status"], "error");
    assert_eq!(failed_calls[0]["span"]["failureClass"], "timeout");
    assert_eq!(
        failed["span"]["attributes"]["causedBySpanId"], failed_calls[0]["span"]["spanId"],
        "{failed}"
    );
    assert_eq!(
        root["span"]["attributes"]["causedBySpanId"], failed["span"]["spanId"],
        "{root}"
    );
    assert_eq!(failed["span"]["nodeAttemptId"], failed["span"]["spanId"]);

    write_artifact(
        "trace_plan_run.json",
        &json!({"planId": plan, "traceId": trace_id, "plan": detail, "trace": tree}),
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
                    return get(&client, format!("{base}/api/traces/{trace_id}")).await;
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
    assert!(
        delegation["span"]["epochId"].is_null() && calls[0]["span"]["epochId"].is_null(),
        "the delegate's prompt is not from the turn's Epoch: {delegation}"
    );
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
async fn cron_started_plan_run_is_found_by_its_cron_job() {
    let home = tempfile::tempdir().expect("temp home");
    let base = start_app(home.path()).await;
    let client = reqwest::Client::new();

    turn(&base, "schedule note").await;
    let plans = get(&client, format!("{base}/api/plans")).await;
    let template = plans["items"][0]["planId"]
        .as_str()
        .expect("template plan id")
        .to_owned();
    let cron = post_json(
        &client,
        format!("{base}/api/cron"),
        json!({
            "name": "Nightly note",
            "schedule": {"kind": "every", "interval_seconds": 3600},
            "target": {"kind": "plan_run", "plan_id": template},
            "enabled": true
        }),
    )
    .await;
    let cron_id = cron["id"].as_str().expect("cron id").to_owned();
    let triggered = post_json(&client, format!("{base}/api/cron/{cron_id}/run"), json!({})).await;
    let plan = triggered["planId"]
        .as_str()
        .expect("scheduled plan id")
        .to_owned();
    assert_ne!(plan, template);

    let list = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let list = get(
                &client,
                format!("{base}/api/traces?cronJobId={cron_id}&limit=10"),
            )
            .await;
            if list["total"].as_i64().unwrap_or(0) >= 2 {
                return list;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .expect("cron and plan run roots appear");

    let items = list["items"].as_array().expect("items");
    assert_eq!(items.len(), 2, "cron root plus plan run root: {list}");
    let cron_root = items
        .iter()
        .find(|item| item["kind"] == "request")
        .unwrap_or_else(|| panic!("cron root: {list}"));
    let run_root = items
        .iter()
        .find(|item| item["kind"] == "plan_run")
        .unwrap_or_else(|| panic!("plan run root: {list}"));
    assert_eq!(cron_root["name"], "cron: Nightly note", "{cron_root}");
    assert_eq!(run_root["name"], "cron: Nightly note", "{run_root}");
    assert_eq!(run_root["cronJobId"], cron_id, "{run_root}");
    assert_eq!(run_root["planId"], plan, "{run_root}");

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
        "trace_cron_plan.json",
        &json!({"cronJobId": cron_id, "planId": plan, "roots": list, "planRun": run_trace}),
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
