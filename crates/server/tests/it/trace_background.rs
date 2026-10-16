//! Traces for ReAct loops that run outside a chat turn's own loop.
//!
//! - A message delivered to an inbox-enabled Agent is one `request` root,
//!   attributed to that Agent, with its `llm_call` children.
//! - A delegation made inside that inbox turn is a `delegation` span under it.
//! - `session_send` and `cron_manage run_now` called from a chat turn open a
//!   child span under the turn's root, not a second root.
//!
//! Failure modes this guards:
//! - the dispatcher runs its loop untraced, so the Agent's work is invisible;
//! - the inbox root lacks the Agent, so filtering by Agent misses it;
//! - a delegate inside the inbox turn has no scope and records no span;
//! - a nested session or cron loop opens its own root beside the turn;
//! - a nested span never closes, leaving the tree `running`.
//!
//! Writes `trace_inbox.json`, `trace_inbox_delegation.json`,
//! `trace_session_send.json`, and `trace_cron_tool.json` to `$CARGO_TARGET_TMPDIR`.
use std::time::Duration;

use axum::{response::Response, routing::post, Json, Router};
use serde_json::{json, Value};

use crate::support::server::write_artifact;
use crate::trace_autonomous::{
    children_of, get, post_json, start_app_with, text, text_of, tool_call, turn,
};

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
    if system.contains("You carry mail for the team.") {
        if last["role"] == "tool" {
            return text("mail delivered with facts");
        }
        if last_user.contains("ask the scout") {
            return tool_call(
                "delegate",
                json!({"agent_name": "scout", "task": "Find three facts"}),
            );
        }
        return text("mail delivered");
    }
    if last["role"] == "tool" {
        return text("nested work done");
    }
    if last_user.contains("relay ping") {
        return text("relay pong");
    }
    if last_user.contains("relay to side session") {
        return tool_call(
            "session_send",
            json!({"sessionId": "side-session", "message": "relay ping"}),
        );
    }
    if let Some(job_id) = last_user
        .split("run cron ")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
    {
        return tool_call("cron_manage", json!({"action": "run_now", "jobId": job_id}));
    }
    text("cron done")
}

async fn start_app(home: &std::path::Path) -> String {
    start_app_with(
        home,
        Router::new().route("/v1/chat/completions", post(mock_completions)),
    )
    .await
}

async fn create_agent(client: &reqwest::Client, base: &str, body: Value) {
    post_json(client, format!("{base}/api/agents"), body).await;
}

/// Waits until `query` lists exactly one settled root, then returns the list and its tree.
async fn settled_single_root(client: &reqwest::Client, base: &str, query: &str) -> (Value, Value) {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let list = get(client, format!("{base}/api/traces?{query}")).await;
            let items = list["items"].as_array().cloned().unwrap_or_default();
            if let Some(root) = items.first() {
                if root["status"] != "running" {
                    assert_eq!(items.len(), 1, "one root: {list}");
                    let trace_id = root["traceId"].as_str().expect("traceId");
                    let tree = get(client, format!("{base}/api/traces/{trace_id}")).await;
                    return (list, tree);
                }
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .expect("root settles")
}

async fn assign(client: &reqwest::Client, base: &str, agent: &str, message: &str) -> Value {
    post_json(
        client,
        format!("{base}/api/agents/{agent}/assign"),
        json!({"message": message}),
    )
    .await
}

#[tokio::test]
async fn inbox_message_is_a_trace_root_attributed_to_the_receiving_agent() {
    let home = tempfile::tempdir().expect("temp home");
    let base = start_app(home.path()).await;
    let client = reqwest::Client::new();
    create_agent(
        &client,
        &base,
        json!({
            "name": "courier",
            "description": "Carries mail",
            "systemPrompt": "You carry mail for the team.",
            "tools": "read",
            "inboxEnabled": true
        }),
    )
    .await;

    let assignment = assign(&client, &base, "courier", "deliver the morning mail").await;
    let (list, tree) = settled_single_root(&client, &base, "agentId=courier&limit=10").await;

    let root = &tree["root"];
    let span = &root["span"];
    assert_eq!(span["kind"], "request", "{span}");
    assert_eq!(span["name"], "inbox: courier", "{span}");
    assert_eq!(span["agentId"], "courier", "{span}");
    assert_eq!(span["status"], "ok", "{span}");
    assert_eq!(span["inputExcerpt"], "deliver the morning mail", "{span}");
    assert_eq!(span["outputExcerpt"], "mail delivered", "{span}");
    assert_eq!(
        span["attributes"]["messageId"], assignment["assignmentId"],
        "{span}"
    );
    assert!(span["parentSpanId"].is_null(), "{span}");
    let calls = children_of(root);
    assert_eq!(calls.len(), 1, "{root}");
    assert_eq!(calls[0]["span"]["kind"], "llm_call");
    assert_eq!(calls[0]["span"]["agentId"], "courier");
    assert_eq!(calls[0]["span"]["outputExcerpt"], "mail delivered");
    assert_eq!(calls[0]["span"]["promptTokens"], 900);

    write_artifact(
        "trace_inbox.json",
        &json!({"assignment": assignment, "roots": list, "trace": tree}),
    );
}

#[tokio::test]
async fn delegation_inside_an_inbox_turn_is_a_child_span_of_it() {
    let home = tempfile::tempdir().expect("temp home");
    let base = start_app(home.path()).await;
    let client = reqwest::Client::new();
    create_agent(
        &client,
        &base,
        json!({
            "name": "scout",
            "description": "Finds facts",
            "systemPrompt": "You scout facts for the team."
        }),
    )
    .await;
    create_agent(
        &client,
        &base,
        json!({
            "name": "courier",
            "description": "Carries mail",
            "systemPrompt": "You carry mail for the team.",
            "tools": "delegate",
            "inboxEnabled": true
        }),
    )
    .await;

    assign(&client, &base, "courier", "ask the scout for facts").await;
    let (list, tree) = settled_single_root(&client, &base, "agentId=courier&limit=10").await;

    let root = &tree["root"];
    assert_eq!(root["span"]["name"], "inbox: courier", "{root}");
    assert_eq!(root["span"]["status"], "ok", "{root}");
    let children = children_of(root);
    let llm_calls: Vec<_> = children
        .iter()
        .filter(|child| child["span"]["kind"] == "llm_call")
        .collect();
    assert_eq!(llm_calls.len(), 2, "{root}");
    assert!(
        children.iter().any(
            |child| child["span"]["kind"] == "tool_call" && child["span"]["name"] == "delegate"
        ),
        "{root}"
    );
    let delegation = children
        .iter()
        .find(|child| child["span"]["kind"] == "delegation")
        .unwrap_or_else(|| panic!("delegation span under the inbox turn: {root}"));
    assert_eq!(delegation["span"]["name"], "scout", "{delegation}");
    assert_eq!(delegation["span"]["agentId"], "scout", "{delegation}");
    assert_eq!(delegation["span"]["status"], "ok", "{delegation}");
    assert_eq!(
        delegation["span"]["traceId"], root["span"]["traceId"],
        "{delegation}"
    );
    let delegate_calls = children_of(delegation);
    assert_eq!(delegate_calls.len(), 1, "{delegation}");
    assert_eq!(
        delegate_calls[0]["span"]["outputExcerpt"],
        "scouted: three facts"
    );

    let scout_roots = get(&client, format!("{base}/api/traces?agentId=scout")).await;
    assert_eq!(scout_roots["total"], 0, "no second root: {scout_roots}");

    write_artifact(
        "trace_inbox_delegation.json",
        &json!({"roots": list, "trace": tree}),
    );
}

/// Runs one desktop turn and returns the single root trace it produced.
async fn single_turn_trace(client: &reqwest::Client, base: &str, message: &str) -> (Value, Value) {
    turn(base, message).await;
    settled_single_root(client, base, "limit=50").await
}

fn nested_span<'a>(root: &'a Value, name: &str) -> &'a Value {
    children_of(root)
        .into_iter()
        .find(|child| child["span"]["kind"] == "request" && child["span"]["name"] == name)
        .unwrap_or_else(|| panic!("{name} span under the turn: {root}"))
}

#[tokio::test]
async fn session_send_from_a_turn_is_a_child_span_of_that_turn() {
    let home = tempfile::tempdir().expect("temp home");
    let base = start_app(home.path()).await;
    let client = reqwest::Client::new();

    let (list, tree) = single_turn_trace(&client, &base, "relay to side session").await;

    let root = &tree["root"];
    assert_eq!(root["span"]["conversationId"], "desktop", "{root}");
    assert_eq!(root["span"]["status"], "ok", "{root}");
    assert!(
        children_of(root)
            .iter()
            .any(|child| child["span"]["kind"] == "tool_call"
                && child["span"]["name"] == "session_send"
                && child["span"]["status"] == "ok"),
        "{root}"
    );
    let session = nested_span(root, "session: side-session");
    let span = &session["span"];
    assert_eq!(span["parentSpanId"], root["span"]["spanId"], "{span}");
    assert_eq!(span["conversationId"], "side-session", "{span}");
    assert_eq!(span["status"], "ok", "{span}");
    assert_eq!(span["inputExcerpt"], "relay ping", "{span}");
    assert_eq!(span["outputExcerpt"], "relay pong", "{span}");
    let calls = children_of(session);
    assert_eq!(calls.len(), 1, "{session}");
    assert_eq!(calls[0]["span"]["kind"], "llm_call");
    assert_eq!(calls[0]["span"]["conversationId"], "side-session");

    write_artifact(
        "trace_session_send.json",
        &json!({"roots": list, "trace": tree}),
    );
}

#[tokio::test]
async fn cron_run_now_from_a_turn_is_a_child_span_of_that_turn() {
    let home = tempfile::tempdir().expect("temp home");
    let base = start_app(home.path()).await;
    let client = reqwest::Client::new();
    let cron = post_json(
        &client,
        format!("{base}/api/cron"),
        json!({
            "name": "Morning digest",
            "schedule": {"kind": "every", "interval_seconds": 3600},
            "target": {"kind": "agent_turn", "message": "cron ping", "title": "Morning digest"},
            "enabled": false
        }),
    )
    .await;
    let cron_id = cron["id"].as_str().expect("cron id").to_owned();

    let (list, tree) = single_turn_trace(&client, &base, &format!("run cron {cron_id} now")).await;

    let root = &tree["root"];
    assert_eq!(root["span"]["conversationId"], "desktop", "{root}");
    assert_eq!(root["span"]["status"], "ok", "{root}");
    let nested = nested_span(root, "cron: Morning digest");
    let span = &nested["span"];
    assert_eq!(span["parentSpanId"], root["span"]["spanId"], "{span}");
    assert_eq!(span["cronJobId"], cron_id, "{span}");
    assert_eq!(span["attributes"]["trigger"], "manual", "{span}");
    assert_eq!(span["attributes"]["cronJobName"], "Morning digest");
    assert_eq!(span["status"], "ok", "{span}");
    assert_eq!(span["outputExcerpt"], "cron done", "{span}");
    let calls = children_of(nested);
    assert_eq!(calls.len(), 1, "{nested}");
    assert_eq!(calls[0]["span"]["kind"], "llm_call");
    assert_eq!(calls[0]["span"]["cronJobId"], cron_id);

    let receipts = get(&client, format!("{base}/api/cron/{cron_id}/runs")).await;
    let runs = receipts["items"].as_array().expect("cron receipts");
    assert_eq!(runs.len(), 1, "{receipts}");
    assert_eq!(runs[0]["id"], span["attributes"]["cronRunId"], "{receipts}");
    assert_eq!(runs[0]["status"], "ok", "{receipts}");
    assert_eq!(runs[0]["sessionId"], span["conversationId"], "{receipts}");
    assert!(runs[0]["completedAt"].is_string(), "{receipts}");

    let cron_roots = get(&client, format!("{base}/api/traces?cronJobId={cron_id}")).await;
    assert_eq!(cron_roots["total"], 0, "no second root: {cron_roots}");

    write_artifact(
        "trace_cron_tool.json",
        &json!({"cronJobId": cron_id, "roots": list, "trace": tree, "receipts": receipts}),
    );
}
