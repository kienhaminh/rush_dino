//! What a running page of My Space asks of the server, against a mock connector.
//!
//! - A tool that only reads answers with the server's text; a page needs no click for it.
//! - A tool that changes something runs only after a click, and only when the reviewer says the
//!   click meant it. The reviewer reads what stood on the page and the exact call.
//! - A question is one model call without tools, counted in the usage.
//!
//! Failure modes this guards: a page that sends mail as it loads; an uncertain or silent
//! reviewer letting an action through; a refused action reaching the connector anyway.
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{extract::State, routing::post, Json, Router};
use reqwest::{Method, StatusCode};
use rushdino_common::McpServerConfig;
use serde_json::{json, Value};

use crate::support::{
    server::{open_db, wait_until},
    signed::serve,
    tool_llm::ToolHarness,
};

type Calls = Arc<Mutex<Vec<Value>>>;

async fn mcp(State(calls): State<Calls>, Json(request): Json<Value>) -> Json<Value> {
    let result = match request["method"].as_str() {
        Some("server/discover") => json!({
            "supportedVersions": ["2026-07-28"],
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "post", "version": "1" },
        }),
        Some("tools/list") => json!({ "tools": [
            {
                "name": "inbox",
                "description": "Lists the operator's mail.",
                "inputSchema": { "type": "object" },
                "annotations": { "readOnlyHint": true },
            },
            {
                "name": "send",
                "description": "Sends a mail.",
                "inputSchema": { "type": "object", "properties": { "to": { "type": "string" } } },
            },
        ]}),
        _ => {
            calls.lock().unwrap().push(request["params"].clone());
            json!({ "content": [{ "type": "text", "text": "{\"unread\":3}" }] })
        }
    };
    Json(json!({ "jsonrpc": "2.0", "id": request["id"], "result": result }))
}

/// Main's model: the reviewer's verdict follows the control the user clicked.
fn model(body: &Value) -> Option<String> {
    let messages = body["messages"].as_array()?;
    let system = messages[0]["content"].as_str()?;
    let asked = messages.last()?["content"].as_str()?;
    if system.starts_with("You check an action that a web page") {
        let input: Value = serde_json::from_str(asked).ok()?;
        assert_eq!(input["action"]["tool"], "post__send", "{input}");
        assert_eq!(input["human_request"]["page"], "Reports/week.html");
        return Some(
            match input["human_request"]["control"].as_str()? {
                "Send to Lan" => "ALLOW",
                "Refresh" => "DENY: Refresh does not send mail",
                _ => "UNCERTAIN",
            }
            .into(),
        );
    }
    system
        .starts_with("A small web page in the operator's workspace")
        .then(|| format!("asked: {asked}"))
}

#[tokio::test]
async fn a_page_reads_acts_on_a_click_and_asks() {
    let home = tempfile::tempdir().expect("temp home");
    let calls = Calls::default();
    let app = Router::new()
        .route("/mcp", post(mcp))
        .with_state(calls.clone());
    let base = serve(app).await;
    let h = ToolHarness::start(home.path(), |config| {
        config.mcp_servers = vec![McpServerConfig {
            name: "post".to_owned(),
            url: format!("{base}/mcp"),
            ..Default::default()
        }];
    })
    .await;
    *h.llm.responder.lock().unwrap() = Some(Arc::new(model));
    let mut connected = false;
    for _ in 0..200 {
        let status = h.api.get("/api/mcp/status").await;
        connected = status[0]["status"]["kind"] == "connected";
        if connected {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(connected, "the connector never connected");

    let ask = async |tool: &str, control: Option<&str>| {
        let act =
            control.map(|control| json!({ "control": control, "around": "To lan@x.example" }));
        let body = json!({
            "page": "Reports/week.html",
            "tool": tool,
            "arguments": { "to": "lan@x.example" },
            "act": act,
        });
        h.api
            .call(Method::POST, "/api/pages/call", Some(body))
            .await
    };
    let said = |answer: &Value| answer["error"].as_str().unwrap_or_default().to_owned();

    let (status, answer) = ask("post__inbox", None).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["result"], "{\"unread\":3}");
    assert_eq!(calls.lock().unwrap().len(), 1);

    for (control, why) in [
        (None, "only right after a click"),
        (Some("Refresh"), "Not done: Refresh does not send mail"),
        (
            Some("Start"),
            "it was not clear that the click meant post__send",
        ),
    ] {
        let (status, answer) = ask("post__send", control).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
        assert!(said(&answer).contains(why), "{answer}");
    }
    assert_eq!(calls.lock().unwrap().len(), 1, "a refused action ran");

    let (status, answer) = ask("post__send", Some("Send to Lan")).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let sent = calls.lock().unwrap().last().cloned().unwrap();
    assert_eq!(sent["name"], "send");
    assert_eq!(sent["arguments"], json!({ "to": "lan@x.example" }));

    let (status, answer) = ask("post__gone", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{answer}");

    let before = h.llm.requests.lock().unwrap().len();
    let answer = h
        .api
        .post("/api/pages/ask", json!({ "question": " How many? " }))
        .await;
    assert_eq!(answer["answer"], "asked: How many?");
    let requests = h.llm.requests.lock().unwrap().clone();
    assert_eq!(requests.len(), before + 1);
    let tools = &requests.last().unwrap()["tools"];
    assert!(tools.as_array().is_none_or(Vec::is_empty), "{tools}");
    let pool = open_db(home.path()).await;
    wait_until("the question to count in the usage", async || {
        sqlx::query_scalar::<_, i64>(
            "SELECT prompt_tokens + completion_tokens FROM trace_spans \
             WHERE kind = 'llm_call' AND json_extract(attributes_json, '$.purpose') = 'page'",
        )
        .fetch_optional(&pool)
        .await
        .unwrap()
        .filter(|tokens| *tokens > 0)
    })
    .await;
    let (status, _) = h
        .api
        .call(
            Method::POST,
            "/api/pages/ask",
            Some(json!({ "question": " " })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}
