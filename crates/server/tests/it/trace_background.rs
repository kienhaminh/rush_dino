//! Traces for ReAct loops that run outside a chat turn's own loop.
//!
//! - A message delivered to an inbox-enabled Agent is one `request` root,
//!   attributed to that Agent, with its `llm_call` children.
//! - A delegation made inside that inbox turn is a `delegation` span under it.
//! - A delegation chain at the maximum depth runs on a worker-sized stack.
//!
//! Failure modes this guards:
//! - the dispatcher runs its loop untraced, so the Agent's work is invisible;
//! - the inbox root lacks the Agent, so filtering by Agent misses it;
//! - a delegate inside the inbox turn has no scope and records no span;
//! - a nested span never closes, leaving the tree `running`;
//! - nested ReAct loops outgrow a 2 MiB stack and abort the process.
//!
//! Writes `trace_inbox.json`, `trace_inbox_delegation.json` and
//! `trace_inbox_max_depth_delegation.json` to `$CARGO_TARGET_TMPDIR`.
use std::time::Duration;

use axum::{response::Response, routing::post, Json, Router};
use serde_json::{json, Value};

use crate::support::server::write_artifact;
use crate::trace_autonomous::{
    children_of, get, post_json, start_app_with, text, text_of, tool_call,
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
    if let Some(level) = system
        .split("You relay work at level ")
        .nth(1)
        .and_then(|rest| rest.chars().next())
        .and_then(|digit| digit.to_digit(10))
    {
        if level == RELAY_LEVELS {
            return text("bottom reached");
        }
        if last["role"] == "tool" {
            return text(&format!("relay {level} done"));
        }
        return tool_call(
            "delegate",
            json!({"agent_name": format!("relay{}", level + 1), "task": "Go one level down"}),
        );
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
        if last_user.contains("relay down") {
            return tool_call(
                "delegate",
                json!({"agent_name": "relay1", "task": "Go one level down"}),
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
        Router::new().merge(crate::support::responses_mock::routes(post(
            mock_completions,
        ))),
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

/// Delegation depth the relay chain reaches: the server's maximum.
const RELAY_LEVELS: u32 = rushdino_agent::tools::delegate_to_agent::MAX_DELEGATION_DEPTH as u32;

/// The deepest delegation chain an inbox turn can start, on a thread with tokio's default
/// 2 MiB worker stack: every nested ReAct loop is polled on that one stack.
#[test]
fn delegation_at_the_max_depth_inside_an_inbox_turn_fits_a_worker_stack() {
    std::thread::Builder::new()
        .name("worker-sized".to_owned())
        .stack_size(2 * 1024 * 1024)
        .spawn(|| {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("runtime")
                .block_on(delegation_at_the_max_depth())
        })
        .expect("spawn thread")
        .join()
        .expect("delegation chain completes without overflowing the stack");
}

async fn delegation_at_the_max_depth() {
    let home = tempfile::tempdir().expect("temp home");
    let base = start_app(home.path()).await;
    let client = reqwest::Client::new();
    for level in 1..=RELAY_LEVELS {
        create_agent(
            &client,
            &base,
            json!({
                "name": format!("relay{level}"),
                "description": "Relays work",
                "systemPrompt": format!("You relay work at level {level}."),
                "tools": "delegate"
            }),
        )
        .await;
    }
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

    assign(&client, &base, "courier", "relay down the chain").await;
    let (list, tree) = settled_single_root(&client, &base, "agentId=courier&limit=10").await;

    let root = &tree["root"];
    assert_eq!(root["span"]["status"], "ok", "{root}");
    assert_eq!(
        root["span"]["outputExcerpt"], "mail delivered with facts",
        "{root}"
    );
    let mut parent = root;
    for level in 1..=RELAY_LEVELS {
        let delegation = children_of(parent)
            .into_iter()
            .find(|child| child["span"]["kind"] == "delegation")
            .unwrap_or_else(|| panic!("delegation at level {level}: {parent}"));
        assert_eq!(delegation["span"]["name"], format!("relay{level}"));
        assert_eq!(delegation["span"]["status"], "ok", "{delegation}");
        let output = if level == RELAY_LEVELS {
            "bottom reached".to_owned()
        } else {
            format!("relay {level} done")
        };
        assert_eq!(delegation["span"]["outputExcerpt"], output, "{delegation}");
        parent = delegation;
    }

    write_artifact(
        "trace_inbox_max_depth_delegation.json",
        &json!({"roots": list, "trace": tree}),
    );
}
