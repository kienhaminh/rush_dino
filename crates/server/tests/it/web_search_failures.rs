//! `web_search` against a local Brave stand-in.
//!
//! - The tool calls the configured `brave_search_endpoint` with the stored key.
//! - A failed search reaches the model as `[tool_error:web_search] <kind>: ...`
//!   with a `Next:` line: 429 is `rate_limited`, 401 `auth_failed`, 502
//!   `unavailable`, and a missing key `not_configured`.
//! - After `rate_limited` or `auth_failed`, later calls in the same turn are
//!   refused without reaching Brave; the next turn may call it again.
//! - A batch that is rate-limited stops sending queries, and keeps the results
//!   it already has.
//! - The turn still completes, and each tool span carries its `errorKind`.
//!
//! Failure modes this guards:
//! - the endpoint stays hard-coded to Brave, so the configured one is never called;
//! - every failure reads the same, so the model cannot tell a rate limit from an outage;
//! - the model keeps calling a rate-limited or unauthorised service within the turn;
//! - a shut-out leaks into the next turn;
//! - a rate-limited batch keeps sending queries, or drops the results it had;
//! - a failed search ends the turn instead of returning to the model.
//!
//! Writes `web_search_endpoint.json`, `web_search_rate_limited.json`,
//! `web_search_failure_kinds.json` and `web_search_not_configured.json` to
//! `$CARGO_TARGET_TMPDIR`.
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use serde_json::{json, Value};

use crate::support::{server::write_artifact, signed::serve, tool_llm::ToolHarness};

const KEY: &str = "brave-fixture-key";

#[derive(Clone, Default)]
struct Brave {
    /// `(query, subscription token)` of every request, in order.
    hits: Arc<Mutex<Vec<(String, String)>>>,
}

async fn brave(
    State(brave): State<Brave>,
    Query(params): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let query = params.get("q").cloned().unwrap_or_default();
    let token = headers
        .get("x-subscription-token")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    brave.hits.lock().unwrap().push((query.clone(), token));
    match query.as_str() {
        "busy" => (
            StatusCode::TOO_MANY_REQUESTS,
            [("retry-after", "30")],
            r#"{"type":"ErrorResponse","error":{"code":"RATE_LIMITED"}}"#,
        )
            .into_response(),
        "locked" => (StatusCode::UNAUTHORIZED, "invalid subscription token").into_response(),
        "down" => (StatusCode::BAD_GATEWAY, "upstream unavailable").into_response(),
        _ => Json(json!({"web": {"results": [{
            "title": "VN-Index closes at 1769",
            "url": "https://example.com/vn-index",
            "description": "The index fell 0.91%."
        }]}}))
        .into_response(),
    }
}

async fn start(home: &std::path::Path, key: Option<&str>) -> (ToolHarness, Brave) {
    let mock = Brave::default();
    let url = serve(
        Router::new()
            .route("/search", get(brave))
            .with_state(mock.clone()),
    )
    .await;
    let h = ToolHarness::start_with_credentials(
        home,
        |config| {
            config.brave_search_endpoint = format!("{url}/search");
            config.security.allowed_external_hosts = vec!["127.0.0.1".to_owned()];
        },
        |credentials| credentials.brave_api_key = key.map(str::to_owned),
    )
    .await;
    (h, mock)
}

fn queries(brave: &Brave) -> Vec<String> {
    brave
        .hits
        .lock()
        .unwrap()
        .iter()
        .map(|(query, _)| query.clone())
        .collect()
}

fn content(message: &Value) -> &str {
    message["content"].as_str().unwrap_or_default()
}

fn search(query: &str) -> (&'static str, Value) {
    ("web_search", json!({"query": query}))
}

/// The `web_search` tool spans of the latest turn in `desktop`, oldest first.
async fn search_spans(h: &ToolHarness) -> Vec<Value> {
    let list = h
        .api
        .get("/api/traces?conversationId=desktop&limit=1")
        .await;
    let trace_id = list["items"][0]["traceId"].as_str().expect("trace id");
    let tree = h.api.get(&format!("/api/traces/{trace_id}")).await;
    tree["root"]["children"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|child| child["span"].clone())
        .filter(|span| span["kind"] == "tool_call" && span["name"] == "web_search")
        .collect()
}

#[tokio::test]
async fn web_search_calls_the_configured_endpoint() {
    let home = tempfile::tempdir().expect("temp home");
    let (h, brave) = start(home.path(), Some(KEY)).await;

    let result = h
        .tool("desktop", "web_search", json!({"query": "vn-index today"}))
        .await;
    let parsed: Value = serde_json::from_str(&result).unwrap_or_default();
    assert_eq!(
        parsed["results"][0]["title"], "VN-Index closes at 1769",
        "{result}"
    );
    let hits = brave.hits.lock().unwrap().clone();
    assert_eq!(hits, vec![("vn-index today".to_owned(), KEY.to_owned())]);

    write_artifact(
        "web_search_endpoint.json",
        &json!({"result": parsed, "hits": hits}),
    );
}

#[tokio::test]
async fn a_rate_limited_search_shuts_web_search_out_for_the_turn() {
    let home = tempfile::tempdir().expect("temp home");
    let (h, brave) = start(home.path(), Some(KEY)).await;

    let results = h
        .steps("desktop", vec![vec![search("busy")], vec![search("again")]])
        .await;
    assert_eq!(results.len(), 2, "{results:?}");
    let limited = content(&results[0]);
    assert!(
        limited.starts_with("[tool_error:web_search] rate_limited: HTTP 429"),
        "{limited}"
    );
    assert!(
        limited.contains("\nNext: The service is rate-limiting this tool"),
        "{limited}"
    );
    let refused = content(&results[1]);
    assert!(
        refused.contains("is unavailable for the rest of this turn: it failed with rate_limited"),
        "{refused}"
    );
    assert_eq!(
        queries(&brave),
        ["busy"],
        "the refused call never reaches Brave"
    );

    let spans = search_spans(&h).await;
    let kinds: Vec<&Value> = spans
        .iter()
        .map(|span| &span["attributes"]["errorKind"])
        .collect();
    assert_eq!(
        kinds,
        [&json!("rate_limited"), &json!("turn_blocked")],
        "{spans:?}"
    );

    write_artifact(
        "web_search_rate_limited.json",
        &json!({"results": results, "brave": queries(&brave), "spans": spans}),
    );
}

#[tokio::test]
async fn each_failure_reaches_the_model_with_its_kind() {
    let home = tempfile::tempdir().expect("temp home");
    let (h, brave) = start(home.path(), Some(KEY)).await;

    let locked = h
        .steps(
            "desktop",
            vec![vec![search("locked")], vec![search("next")]],
        )
        .await;
    let auth = content(&locked[0]);
    assert!(
        auth.starts_with("[tool_error:web_search] auth_failed: HTTP 401"),
        "{auth}"
    );
    assert!(auth.contains("\nNext: The service rejected"), "{auth}");
    assert!(
        content(&locked[1]).contains("it failed with auth_failed"),
        "{locked:?}"
    );

    let down = h
        .tool("desktop", "web_search", json!({"query": "down"}))
        .await;
    assert!(
        down.starts_with("[tool_error:web_search] unavailable: HTTP 502"),
        "a new turn calls the service again: {down}"
    );
    assert!(
        down.contains("\nNext: The service is down or unreachable"),
        "{down}"
    );

    let batch = h
        .tool(
            "desktop",
            "web_search",
            json!({"queries": ["vn-index", "busy", "never sent"]}),
        )
        .await;
    let parsed: Value = serde_json::from_str(&batch).unwrap_or_default();
    let searches = parsed["searches"].as_array().cloned().unwrap_or_default();
    assert_eq!(searches.len(), 2, "{batch}");
    assert_eq!(
        searches[0]["results"][0]["title"], "VN-Index closes at 1769",
        "{batch}"
    );
    assert!(
        searches[1]["error"]
            .as_str()
            .unwrap_or_default()
            .contains("rate_limited"),
        "{batch}"
    );
    assert_eq!(
        queries(&brave),
        ["locked", "down", "vn-index", "busy"],
        "a rate-limited batch stops sending queries"
    );

    write_artifact(
        "web_search_failure_kinds.json",
        &json!({"authFailed": locked, "unavailable": down, "batch": parsed,
                "brave": queries(&brave)}),
    );
}

#[tokio::test]
async fn a_missing_key_is_not_configured() {
    let home = tempfile::tempdir().expect("temp home");
    let (h, brave) = start(home.path(), None).await;

    let result = h
        .tool("desktop", "web_search", json!({"query": "vn-index"}))
        .await;
    assert!(
        result.starts_with(
            "[tool_error:web_search] not_configured: no Brave Search API key is configured"
        ),
        "{result}"
    );
    assert!(
        result.contains("\nNext: The tool is not set up"),
        "{result}"
    );
    assert!(queries(&brave).is_empty());

    write_artifact("web_search_not_configured.json", &json!({"result": result}));
}
