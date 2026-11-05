//! A general background session runs as RushDino with the tools of its kind of
//! action.
//!
//! Failure modes this guards:
//! - a kind ends up with an empty or widened allow-list, or a name that is not a tool;
//! - the provider is offered a tool outside the list (Main's other tools);
//! - a call to a tool outside the list runs, or is refused without the run recording an error;
//! - the session prompt lists tools the session cannot call, or loses the UI-action note;
//!
//! Writes `$CARGO_TARGET_TMPDIR/background_scope.json`.
use crate::support::{server::write_artifact, tool_llm::ToolHarness};
use reqwest::Method;
use rushdino_agent::BackgroundKind;
use serde_json::{json, Value};

const EXPECTED: [(&str, &[&str]); 3] = [
    ("machine_review", &["bash", "read"]),
    ("disk_review", &["bash", "read"]),
    ("automation_investigation", &["bash", "read"]),
];

async fn run_background(h: &ToolHarness, kind: &str, message: &str) -> Value {
    let (status, run) = h
        .api
        .call(
            Method::POST,
            "/api/background-runs",
            Some(json!({"message": message, "title": kind, "kind": kind})),
        )
        .await;
    assert!(status.is_success(), "{run}");
    let id = run["id"].as_str().expect("run id");
    h.api
        .get(&format!(
            "/api/runs/{id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await
}

/// Provider requests of the run whose user message is `message`.
fn requests_for(h: &ToolHarness, message: &str) -> Vec<Value> {
    h.requests
        .lock()
        .unwrap()
        .iter()
        .filter(|request| {
            request["messages"].as_array().is_some_and(|all| {
                all.iter()
                    .any(|m| m["role"] == "user" && m["content"] == message)
            })
        })
        .cloned()
        .collect()
}

fn advertised(request: &Value) -> Vec<String> {
    let mut names: Vec<String> = request["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .map(|tool| tool["function"]["name"].as_str().expect("name").to_owned())
        .collect();
    names.sort();
    names
}

/// The tool messages the model got back after its calls, in order.
fn tool_replies(request: &Value) -> Vec<String> {
    let all = request["messages"].as_array().expect("messages");
    let assistant = all
        .iter()
        .rposition(|m| m["role"] == "assistant")
        .expect("assistant tool calls");
    all[assistant + 1..]
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| m["content"].as_str().expect("tool content").to_owned())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn each_kind_offers_only_its_tools_and_refuses_the_rest() {
    let home = tempfile::tempdir().expect("home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let mut artifact = json!({});

    assert_eq!(BackgroundKind::ALL.len(), EXPECTED.len());
    for (name, tools) in EXPECTED {
        let kind = BackgroundKind::parse(name).expect("known kind");
        assert!(!kind.tools().is_empty(), "{name} has no tools");
        assert_eq!(kind.tools(), tools, "{name}");
    }

    for (name, tools) in EXPECTED {
        let message = format!("Inspect for {name}.");
        let done = run_background(&h, name, &message).await;
        assert_eq!(done["state"], "completed", "{done}");
        let requests = requests_for(&h, &message);
        assert_eq!(requests.len(), 1, "{name}");
        assert_eq!(
            advertised(&requests[0]),
            tools,
            "{name} offered other tools"
        );
        let system = requests[0]["messages"][0]["content"].as_str().unwrap();
        assert!(system.contains("executing a UI action"), "{name}");
        assert!(!system.contains("delegate"), "{name} prompt lists delegate");
        let session = done["sessionId"].as_str().expect("session id");
        let variant: String =
            sqlx::query_scalar("SELECT variant FROM conversation_epochs WHERE conversation_id=?")
                .bind(session)
                .fetch_one(h.state.pool().as_ref())
                .await
                .expect("the session is bound to an Epoch");
        assert_eq!(variant, "operator", "{name} does not run as RushDino");
        let history = h
            .api
            .get(&format!("/api/conversations/{session}?pending=true"))
            .await;
        assert_eq!(
            history["pendingChanges"], false,
            "{name} Epoch drifts from its own tools: {history}"
        );
        let notice: String =
            sqlx::query_scalar("SELECT content FROM messages WHERE conversation_id=? AND id=?")
                .bind(session)
                .bind(format!("delegation-unavailable-{session}"))
                .fetch_one(h.state.pool().as_ref())
                .await
                .expect("delegation notice");
        assert_eq!(
            notice, "Delegation was not available.",
            "{name} did not tell the operator"
        );
        artifact[name] =
            json!({"advertised": advertised(&requests[0]), "epochId": history["epochId"]});
    }

    let refused = [
        ("delegate", json!({"agent_name": "rex", "task": "x"})),
        ("write", json!({"path": "outside.txt", "content": "x"})),
        (
            "edit",
            json!({"path": "USER.md", "oldText": "a", "newText": "b"}),
        ),
        ("web_search", json!({"query": "x"})),
    ];
    let mut calls: Vec<Value> = refused
        .iter()
        .map(|(tool, args)| json!({"tool": tool, "args": args}))
        .collect();
    calls.push(json!({"tool": "read", "args": {"path": "USER.md"}}));
    let message = json!({"calls": calls}).to_string();
    let done = run_background(&h, "machine_review", &message).await;
    assert_eq!(done["state"], "completed", "{done}");
    let requests = requests_for(&h, &message);
    assert_eq!(requests.len(), 2, "one call round, then the answer");
    let replies = tool_replies(&requests[1]);
    assert_eq!(replies.len(), refused.len() + 1);
    for ((tool, _), reply) in refused.iter().zip(&replies) {
        assert!(reply.contains("tool not found"), "{tool} ran: {reply}");
    }
    assert!(
        !replies.last().unwrap().contains("tool not found"),
        "the allowed read did not run: {replies:?}"
    );
    let run_id = done["id"].as_str().unwrap();
    let detail = h.api.get(&format!("/api/runs/{run_id}")).await;
    let events = detail["events"].as_array().expect("events");
    for (tool, _) in &refused {
        assert!(
            events
                .iter()
                .any(|event| event["toolName"] == *tool && event["eventType"] == "tool_failed"),
            "the run did not record the refused {tool} call: {detail}"
        );
    }
    assert!(
        events
            .iter()
            .any(|event| event["toolName"] == "read" && event["eventType"] == "tool_finished"),
        "{detail}"
    );
    artifact["refusedCalls"] = json!({"replies": replies, "events": events});

    write_artifact("background_scope.json", &artifact);
    h.stop().await;
}
