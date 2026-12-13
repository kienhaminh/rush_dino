//! Traces for ReAct loops that run outside a chat turn's own loop.
//!
//! - A message delivered to an inbox-enabled Agent is one `request` root,
//!   attributed to that Agent, with its `llm_call` children.
//! - A `message_agent` delegation made inside that inbox turn traces both actors.
//!
//! Failure modes this guards:
//! - the dispatcher runs its loop untraced, so the Agent's work is invisible;
//! - the inbox root lacks the Agent, so filtering by Agent misses it;
//!
//! Writes `trace_inbox.json` and `trace_inbox_message_agent.json` to `$CARGO_TARGET_TMPDIR`.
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
    if system.contains("You carry mail for the team.") {
        if last["role"] == "tool" {
            return text("mail delivered with facts");
        }
        // The scout's reply quotes this task in its "Recent Task Log", so match the
        // operator's own message only, or every reply would re-delegate.
        if last_user.ends_with("ask the scout for facts") {
            return tool_call(
                "message_agent",
                json!({"to": "scout", "content": "Find three facts"}),
            );
        }
        return text("mail delivered");
    }
    if last["role"] == "tool" {
        return text("nested work done");
    }
    text("done")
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

/// Creates a bot that does not greet first (`rushdino_agent::bot_greeting`), so its only trace
/// roots are the ones a test makes.
async fn create_agent(client: &reqwest::Client, base: &str, mut body: Value) -> String {
    body["greet"] = json!(false);
    let agent = post_json(client, format!("{base}/api/agents"), body).await;
    agent["id"].as_str().expect("created bot UUID").to_owned()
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
    let courier_id = create_agent(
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
    let (list, tree) =
        settled_single_root(&client, &base, &format!("agentId={courier_id}&limit=10")).await;

    let root = &tree["root"];
    let span = &root["span"];
    assert_eq!(span["kind"], "request", "{span}");
    assert_eq!(span["name"], "inbox: courier", "{span}");
    assert_eq!(span["agentId"], courier_id, "{span}");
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
    assert_eq!(calls[0]["span"]["agentId"], courier_id);
    assert_eq!(calls[0]["span"]["outputExcerpt"], "mail delivered");
    assert_eq!(calls[0]["span"]["promptTokens"], 900);

    write_artifact(
        "trace_inbox.json",
        &json!({"assignment": assignment, "roots": list, "trace": tree}),
    );
}

#[tokio::test]
async fn message_agent_inside_an_inbox_turn_traces_both_actors() {
    let home = tempfile::tempdir().expect("temp home");
    let base = start_app(home.path()).await;
    let client = reqwest::Client::new();
    let scout_id = create_agent(
        &client,
        &base,
        json!({
            "name": "scout",
            "description": "Finds facts",
            "systemPrompt": "You scout facts for the team.",
            "inboxEnabled": true
        }),
    )
    .await;
    let courier_id = create_agent(
        &client,
        &base,
        json!({
            "name": "courier",
            "description": "Carries mail",
            "systemPrompt": "You carry mail for the team.",
            "tools": "message_agent",
            "inboxEnabled": true
        }),
    )
    .await;

    assign(&client, &base, "courier", "ask the scout for facts").await;
    let courier_tree = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let list = get(
                &client,
                format!("{base}/api/traces?agentId={courier_id}&limit=10"),
            )
            .await;
            for item in list["items"].as_array().into_iter().flatten() {
                if item["status"] != "running" {
                    let trace_id = item["traceId"].as_str().expect("traceId");
                    let tree = get(&client, format!("{base}/api/traces/{trace_id}")).await;
                    if children_of(&tree["root"]).iter().any(|child| {
                        child["span"]["kind"] == "tool_call"
                            && child["span"]["name"] == "message_agent"
                    }) {
                        return tree;
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .expect("courier trace settles");

    let courier_root = &courier_tree["root"];
    assert_eq!(
        courier_root["span"]["name"], "inbox: courier",
        "{courier_root}"
    );
    assert_eq!(
        courier_root["span"]["agentId"], courier_id,
        "{courier_root}"
    );
    assert_eq!(courier_root["span"]["status"], "ok", "{courier_root}");

    let (scout_list, scout_tree) =
        settled_single_root(&client, &base, &format!("agentId={scout_id}&limit=10")).await;
    let scout_root = &scout_tree["root"];
    assert_eq!(scout_root["span"]["name"], "inbox: scout", "{scout_root}");
    assert_eq!(scout_root["span"]["agentId"], scout_id, "{scout_root}");
    assert_eq!(scout_root["span"]["status"], "ok", "{scout_root}");
    let scout_calls = children_of(scout_root);
    assert_eq!(scout_calls.len(), 1, "{scout_root}");
    assert_eq!(scout_calls[0]["span"]["agentId"], scout_id);
    assert_eq!(
        scout_calls[0]["span"]["outputExcerpt"],
        "scouted: three facts"
    );

    write_artifact(
        "trace_inbox_message_agent.json",
        &json!({
            "courierTree": courier_tree,
            "scoutRoots": scout_list,
            "scoutTree": scout_tree,
        }),
    );
}
