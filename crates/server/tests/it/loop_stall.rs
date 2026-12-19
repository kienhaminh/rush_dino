//! Loop stalls and max-iteration turns.
//!
//! - A turn that calls the same tool with the same arguments three times in a
//!   row does not run the third call: its `tool_call` span is `error` /
//!   `loop_stall`, the model sees the refusal, and persistent repetition stops
//!   the turn with an error. No extra provider call fabricates an answer.
//! - Three identical calls in one response are refused the same way.
//! - The same repetition inside a delegation fails the delegation; the
//!   delegating turn can still answer through the `delegate` result.
//! - A turn that reaches `max_iterations` gets one last request with `tool_choice: none`
//!   and answers from what it has; the trace carries `maxIterationsReached: true`. A
//!   provider that still returns tool calls there runs none of them, and the turn stops
//!   with an error that wakes Main's recovery.
//! - `[limits] repeated_tool_calls` raises the threshold; a partial `[limits]`
//!   section keeps the other defaults.
//!
//! Failure modes this guards:
//! - a forced no-tools summary disguises a safety stop as success;
//! - the repeated call still runs, or a call before the limit is refused;
//! - the refusal never reaches the model;
//! - a stalled root closes `ok`, or without `loopStall`, or as `maxIterationsReached`;
//! - the last step at `max_iterations` offers tools, runs one, or fails a turn that answered;
//! - a stalled delegate prevents the delegating turn from answering;
//! - varied arguments are mistaken for a loop;
//! - a `[limits]` section without the new key fails to load or loses it.
//!
//! Writes `loop_stall_turn.json`, `loop_stall_burst.json`, `loop_stall_delegation.json`,
//! `loop_max_iterations.json`, and `loop_stall_config.json` to `$CARGO_TARGET_TMPDIR`.
use crate::support;
use crate::support::text_of;
use crate::support::{server::write_artifact, signed, signed::serve};

use std::{path::Path, time::Duration};

use axum::{
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};

const MODEL: &str = "gpt-6.2-astra";
const SECRET: &str = "loop-stall-secret";

fn sse(delta: Value) -> Response {
    let usage = json!({
        "id": "x", "object": "chat.completion.chunk", "choices": [],
        "usage": {"prompt_tokens": 100, "completion_tokens": 10, "total_tokens": 110},
    });
    format!("data: {delta}\n\ndata: {usage}\n\ndata: [DONE]\n\n").into_response()
}

fn text(content: &str) -> Response {
    sse(json!({
        "id": "x", "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"content": content}, "finish_reason": "stop"}],
    }))
}

fn tool_call(id: String, name: &str, arguments: Value) -> Response {
    tool_calls(vec![(id, name, arguments)])
}

fn tool_calls(calls: Vec<(String, &str, Value)>) -> Response {
    let calls: Vec<Value> = calls
        .into_iter()
        .enumerate()
        .map(|(index, (id, name, arguments))| {
            json!({
                "index": index, "id": id, "type": "function",
                "function": {"name": name, "arguments": arguments.to_string()},
            })
        })
        .collect();
    sse(json!({
        "id": "x", "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"tool_calls": calls}, "finish_reason": "tool_calls"}],
    }))
}

/// A user message the person sent, not runtime context such as the wrap-up notice.
fn is_user_input(message: &Value) -> bool {
    message["role"] == "user" && !text_of(message).starts_with("[runtime context")
}

async fn mock_completions(Json(body): Json<Value>) -> Response {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let system = messages.first().map(text_of).unwrap_or_default();
    let last_user = messages
        .iter()
        .rev()
        .find(|m| is_user_input(m))
        .map(text_of)
        .unwrap_or_default();
    let tool_results = messages
        .iter()
        .rev()
        .take_while(|m| !is_user_input(m))
        .filter(|m| m["role"] == "tool")
        .count();
    let refused = messages
        .iter()
        .rev()
        .take_while(|m| !is_user_input(m))
        .any(|m| m["role"] == "tool" && text_of(m).contains("loop detected:"));
    let tools_listed = body["tools"].as_array().is_some_and(|t| !t.is_empty());
    // Stands for a provider that ignores `tool_choice: none` and keeps calling tools.
    if tools_listed
        && last_user.contains("auto recover please")
        && !last_user.contains("Server recovery wake-up")
    {
        return tool_call(
            format!("call_{tool_results}"),
            "bash",
            json!({"command": format!("printf glob-{tool_results}")}),
        );
    }
    let has_tools = tools_listed && body["tool_choice"] != "none";
    if !has_tools {
        if refused {
            return text("Stopped repeating glob.");
        }
        return text("Wrapped up after exploring.");
    }
    let id = format!("call_{tool_results}");
    if system.contains("You loop on glob.") {
        return tool_call(id, "bash", json!({"command": "printf glob-md"}));
    }
    if last_user.contains("loop please") {
        return tool_call(id, "bash", json!({"command": "printf glob-md"}));
    }
    if last_user.contains("burst please") {
        return tool_calls(
            (0..4)
                .map(|n| {
                    (
                        format!("call_{tool_results}_{n}"),
                        "bash",
                        json!({"command": "printf glob-md"}),
                    )
                })
                .collect(),
        );
    }
    if last_user.contains("pivot please") {
        if tool_results >= 4 {
            return text("");
        }
        if refused {
            return tool_call(id, "send_user", json!({"text": "Pivoted after refusal."}));
        }
        return tool_call(id, "bash", json!({"command": "printf glob-md"}));
    }
    if last_user.contains("Server recovery wake-up") && last_user.contains("auto recover please") {
        return text("I hit the step limit and recovered with a summary.");
    }
    if last_user.contains("auto recover please") {
        return tool_call(
            id,
            "bash",
            json!({"command": format!("printf glob-{tool_results}")}),
        );
    }
    if last_user.contains("wander please") {
        return tool_call(
            id,
            "bash",
            json!({"command": format!("printf glob-{tool_results}")}),
        );
    }
    if last_user.contains("four times please") {
        if tool_results >= 4 {
            return text("Done after four identical calls.");
        }
        return tool_call(id, "bash", json!({"command": "printf glob-md"}));
    }
    text("ok")
}

async fn get(client: &reqwest::Client, url: String) -> Value {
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

async fn post_json(client: &reqwest::Client, url: String, body: Value) -> Value {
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

/// Sends one chat message and returns its durable terminal run snapshot.
async fn turn(base: &str, message: &str) -> Value {
    let api = signed::Signed::new(base.to_owned(), SECRET);
    let run = api
        .post(
            "/api/runs",
            json!({"conversationId":"desktop","message":message}),
        )
        .await;
    api.wait_terminal(run["id"].as_str().unwrap()).await
}

async fn start_app(home: &Path, config_toml: &str) -> (String, AppConfig) {
    let mock = serve(
        Router::new().merge(crate::support::responses_mock::routes(post(
            mock_completions,
        ))),
    )
    .await;
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("create home");
    let config_path = home.join("config.toml");
    let mut raw = std::fs::read_to_string(&config_path).unwrap_or_default();
    raw.push('\n');
    raw.push_str(config_toml);
    std::fs::write(&config_path, raw).expect("write config");
    let mut config = AppConfig::load_from_path(&config_path).expect("load config");
    config.profiles = vec![ProviderProfile {
        id: "loop-mock".to_owned(),
        name: "loop-mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        base_url: Some(format!("{mock}/v1")),
    }];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "loop-mock".to_owned(),
        model: MODEL.to_owned(),
    });
    let mut credentials = CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        ..Default::default()
    };
    credentials.profiles.insert(
        "loop-mock".to_owned(),
        ProfileSecrets {
            api_key: None,
            access_token: Some("test-key".to_owned()),
            refresh_token: None,
            token_expires_at: None,
        },
    );
    let loaded = config.clone();
    let base = serve(support::build_test_app(home, config, credentials).await).await;
    (base, loaded)
}

fn children_of(node: &Value) -> Vec<&Value> {
    node["children"]
        .as_array()
        .map(|items| items.iter().collect())
        .unwrap_or_default()
}

fn tool_calls_named<'a>(node: &'a Value, name: &str) -> Vec<&'a Value> {
    children_of(node)
        .into_iter()
        .filter(|child| child["span"]["kind"] == "tool_call" && child["span"]["name"] == name)
        .collect()
}

/// The closed trace of the latest turn in the `desktop` conversation.
async fn settled_turn_trace(client: &reqwest::Client, base: &str) -> Value {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let list = get(
                client,
                format!("{base}/api/traces?conversationId=desktop&limit=5"),
            )
            .await;
            if let Some(root) = list["items"].as_array().and_then(|items| items.first()) {
                if root["status"] != "running" {
                    let trace_id = root["traceId"].as_str().expect("traceId");
                    let tree = get(client, format!("{base}/api/traces/{trace_id}")).await;
                    let open = children_of(&tree["root"])
                        .iter()
                        .any(|child| child["span"]["status"] == "running");
                    // Runtime completion can project a terminal root before the
                    // queued trace finish writes its final output and attributes.
                    if !open && tree["root"]["span"]["outputExcerpt"].is_string() {
                        return tree;
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .expect("turn trace closes")
}

/// Splits repeated `bash` calls into those refused as a loop and the two that ran.
fn refused_third_bash(case: &str, node: &Value) -> (Value, Vec<Value>) {
    let calls = tool_calls_named(node, "bash");
    let (refused, ran): (Vec<_>, Vec<_>) = calls
        .into_iter()
        .map(|call| call["span"].clone())
        .partition(|span| span["failureClass"] == "loop_stall");
    assert_eq!(ran.len(), 2, "{case}: {node}");
    assert_eq!(refused.len(), 2, "{case}: {node}");
    let refused = refused.into_iter().next().unwrap_or_default();
    assert_eq!(refused["status"], "error", "{case}: {refused}");
    let output = refused["outputExcerpt"].as_str().unwrap_or_default();
    assert!(output.contains("loop detected:"), "{case}: {refused}");
    assert!(output.contains("3 times in a row"), "{case}: {refused}");
    assert!(output.contains("not run"), "{case}: {refused}");
    (refused, ran)
}

fn assert_ran_ok(case: &str, ran: &[Value]) {
    for span in ran {
        assert_eq!(span["status"], "ok", "{case}: {span}");
        assert!(span["failureClass"].is_null(), "{case}: {span}");
    }
}

fn assert_stopped_after_stall(case: &str, span: &Value) {
    assert_eq!(span["status"], "error", "{case}: {span}");
    assert_eq!(span["attributes"]["loopStall"], true, "{case}: {span}");
    assert!(
        span["attributes"].get("maxIterationsReached").is_none(),
        "{case}: {span}"
    );
}

#[tokio::test]
async fn identical_tool_calls_stop_without_a_forced_answer() {
    for (case, message, artifact) in [
        ("across responses", "loop please", "loop_stall_turn.json"),
        ("in one response", "burst please", "loop_stall_burst.json"),
    ] {
        let home = tempfile::tempdir().expect("temp home");
        let (base, _) = start_app(home.path(), "[agent]\nauto_recovery = false\n").await;
        let client = reqwest::Client::new();

        let outcome = turn(&base, message).await;
        assert_eq!(outcome["state"], "failed", "{case}: {outcome}");

        let tree = settled_turn_trace(&client, &base).await;
        let root = &tree["root"];
        assert_eq!(root["span"]["kind"], "request", "{case}: {root}");
        assert_stopped_after_stall(case, &root["span"]);
        assert!(
            children_of(root)
                .iter()
                .all(|child| { child["span"]["attributes"]["purpose"] != "wrap_up" }),
            "no forced answer: {root}"
        );
        let (refused, ran) = refused_third_bash(case, root);
        assert_ran_ok(case, &ran);

        let failed = get(
            &client,
            format!("{base}/api/traces?conversationId=desktop&status=error&limit=5"),
        )
        .await;
        assert_eq!(
            failed["total"], 1,
            "{case}: a safety stop is a failed turn: {failed}"
        );

        write_artifact(
            artifact,
            &json!({"case": case, "outcome": outcome, "refused": refused, "trace": tree, "failedRoots": failed}),
        );
    }

    let home = tempfile::tempdir().expect("temp home");
    let (base, _) = start_app(home.path(), "").await;
    let client = reqwest::Client::new();
    let outcome = turn(&base, "pivot please").await;
    assert_eq!(outcome["state"], "completed", "pivot: {outcome}");
    assert_eq!(
        outcome["outputText"], "Pivoted after refusal.",
        "pivot: {outcome}"
    );
    let tree = settled_turn_trace(&client, &base).await;
    let root = &tree["root"];
    assert_eq!(root["span"]["status"], "ok", "pivot: {root}");
    assert!(
        root["span"]["attributes"].get("loopStall").is_none(),
        "pivot after soft refusal should not mark loopStall: {root}"
    );
    assert_eq!(tool_calls_named(root, "bash").len(), 3, "pivot: {root}");
    assert_eq!(
        tool_calls_named(root, "send_user").len(),
        1,
        "pivot: {root}"
    );
}

#[tokio::test]
async fn repeated_calls_fail_the_inbox_turn_without_failing_main() {
    let home = tempfile::tempdir().expect("temp home");
    let (base, _) = start_app(home.path(), "").await;
    let client = reqwest::Client::new();
    post_json(
        &client,
        format!("{base}/api/agents"),
        json!({
            "name": "looper",
            "description": "Gets stuck",
            "systemPrompt": "You loop on glob.",
            "inboxEnabled": true
        }),
    )
    .await;

    let assigned = post_json(
        &client,
        format!("{base}/api/agents/looper/assign"),
        json!({"message": "Find the markdown files"}),
    )
    .await;
    assert!(assigned["assignmentId"].is_string(), "{assigned}");

    let tree = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let list = get(&client, format!("{base}/api/traces?agentId=looper&limit=5")).await;
            if let Some(root) = list["items"].as_array().and_then(|items| items.first()) {
                if root["status"] != "running" {
                    let trace_id = root["traceId"].as_str().expect("traceId");
                    let tree = get(&client, format!("{base}/api/traces/{trace_id}")).await;
                    let open = children_of(&tree["root"])
                        .iter()
                        .any(|child| child["span"]["status"] == "running");
                    if !open && tree["root"]["span"]["outputExcerpt"].is_string() {
                        return tree;
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .expect("looper inbox trace closes");

    let root = &tree["root"];
    assert_eq!(root["span"]["name"], "inbox: looper", "{root}");
    assert_stopped_after_stall("inbox", &root["span"]);
    refused_third_bash("inbox", root);

    write_artifact(
        "loop_stall_inbox.json",
        &json!({"assigned": assigned, "trace": tree}),
    );
}

#[tokio::test]
async fn max_iterations_ends_with_a_tools_off_answer() {
    let home = tempfile::tempdir().expect("temp home");
    let (base, _) = start_app(
        home.path(),
        "[agent]\nmax_iterations = 3\nauto_recovery = false\n",
    )
    .await;
    let client = reqwest::Client::new();

    let outcome = turn(&base, "wander please").await;
    assert_eq!(outcome["state"], "completed", "{outcome}");
    assert_eq!(
        outcome["outputText"], "Wrapped up after exploring.",
        "{outcome}"
    );

    let tree = settled_turn_trace(&client, &base).await;
    let root = &tree["root"];
    assert_eq!(
        root["span"]["attributes"]["maxIterationsReached"], true,
        "{root}"
    );
    assert!(
        root["span"]["attributes"].get("loopStall").is_none(),
        "{root}"
    );
    assert_eq!(tool_calls_named(root, "bash").len(), 3, "{root}");
    let calls: Vec<_> = children_of(root)
        .into_iter()
        .filter(|child| child["span"]["kind"] == "llm_call")
        .collect();
    assert_eq!(
        calls.len(),
        4,
        "one tools-off answer after the last tool round: {root}"
    );

    write_artifact(
        "loop_max_iterations.json",
        &json!({"outcome": outcome, "trace": tree}),
    );
}

#[tokio::test]
async fn auto_recovery_wakes_main_after_max_iterations_without_fake_user_bubble() {
    let home = tempfile::tempdir().expect("temp home");
    let (base, _) = start_app(home.path(), "[agent]\nmax_iterations = 1\n").await;
    let client = reqwest::Client::new();

    let outcome = turn(&base, "auto recover please").await;
    assert_eq!(outcome["state"], "failed", "{outcome}");

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let recovered = loop {
        let detail = get(&client, format!("{base}/api/conversations/desktop")).await;
        let has_recovery_reply =
            detail["messages"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|message| {
                    message["role"] == "assistant"
                        && text_of(message)
                            .contains("I hit the step limit and recovered with a summary.")
                });
        if detail["activeRun"].is_null() && has_recovery_reply {
            break detail;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for auto recovery reply: {detail}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };

    let messages = recovered["messages"]
        .as_array()
        .expect("conversation messages");
    assert!(
        messages
            .iter()
            .all(|m| m["role"] != "user" || !text_of(m).contains("[Started by agent recovery")),
        "recovery brief must remain ephemeral and never render as a user bubble: {recovered}"
    );
}

#[tokio::test]
async fn repeated_call_threshold_comes_from_a_partial_limits_section() {
    // A pre-ADR-0033 section holding only a removed spend cap still loads.
    let legacy = tempfile::tempdir().expect("temp home");
    std::fs::write(
        legacy.path().join("config.toml"),
        "[limits]\ndaily_usd_global = 1.5\n",
    )
    .expect("write config");
    let legacy_config = AppConfig::load_from_path(&legacy.path().join("config.toml"))
        .expect("partial [limits] loads");
    assert_eq!(legacy_config.limits.repeated_tool_calls, 3);

    let home = tempfile::tempdir().expect("temp home");
    let (base, loaded) = start_app(home.path(), "[limits]\nrepeated_tool_calls = 5\n").await;
    assert_eq!(loaded.limits.repeated_tool_calls, 5);
    let client = reqwest::Client::new();

    let outcome = turn(&base, "four times please").await;
    assert_eq!(outcome["state"], "completed", "{outcome}");
    assert_eq!(
        outcome["outputText"], "Done after four identical calls.",
        "{outcome}"
    );
    let tree = settled_turn_trace(&client, &base).await;
    let root = &tree["root"];
    assert_eq!(root["span"]["status"], "ok", "{root}");
    assert_eq!(tool_calls_named(root, "bash").len(), 4, "{root}");

    write_artifact(
        "loop_stall_config.json",
        &json!({
            "legacyLimits": {
                "repeatedToolCalls": legacy_config.limits.repeated_tool_calls,
            },
            "raisedLimits": {
                "repeatedToolCalls": loaded.limits.repeated_tool_calls,
            },
            "outcome": outcome,
            "trace": tree,
        }),
    );
}
