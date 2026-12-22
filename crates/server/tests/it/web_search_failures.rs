//! `web_search` against a local TinyFish stand-in.
//!
//! - The tool calls the configured `tinyfish_search_endpoint` with the stored key.
//! - A failed search reaches the model as `[tool_error:web_search] <kind>: ...`
//!   with a `Next:` line: 429 is `rate_limited`, 401 `auth_failed`, 502
//!   `unavailable`, and a missing key `not_configured`.
//! - After `auth_failed`, a further `web_search` call is refused without
//!   reaching TinyFish for the rest of the turn; the next turn may call it
//!   again. `rate_limited` stays retryable in the turn (up to 6 calls per
//!   turn). The schema is offered for the rest of the turn after discovery,
//!   keeping the list stable.
//! - A batch that is rate-limited stops sending queries, and keeps the results
//!   it already has.
//! - The turn still completes, and each tool span carries its `errorKind`.
//!
//! Failure modes this guards:
//! - the endpoint stays hard-coded to TinyFish, so the configured one is never called;
//! - every failure reads the same, so the model cannot tell a rate limit from an outage;
//! - the model keeps calling an unauthorised service within the turn;
//! - the loaded tool list changes after discovery and breaks the provider cache;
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

use crate::support::{
    server::write_artifact,
    signed::serve,
    tool_llm::{outside_body, ToolHarness},
};

const KEY: &str = "tinyfish-fixture-key";

#[derive(Clone, Default)]
struct TinyFish {
    /// `(query, X-API-Key)` of every request, in order.
    hits: Arc<Mutex<Vec<(String, String)>>>,
}

async fn tinyfish(
    State(tinyfish): State<TinyFish>,
    Query(params): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let query = params.get("query").cloned().unwrap_or_default();
    let token = headers
        .get("x-api-key")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    tinyfish.hits.lock().unwrap().push((query.clone(), token));
    match query.as_str() {
        "busy" => (
            StatusCode::TOO_MANY_REQUESTS,
            [("retry-after", "30")],
            r#"{"type":"ErrorResponse","error":{"code":"RATE_LIMITED"}}"#,
        )
            .into_response(),
        "locked" => (StatusCode::UNAUTHORIZED, "invalid API key").into_response(),
        "down" => (StatusCode::BAD_GATEWAY, "upstream unavailable").into_response(),
        _ => Json(json!({
            "query": query,
            "results": [{
                "position": 1,
                "site_name": "example.com",
                "title": "VN-Index closes at 1769",
                "url": "https://example.com/vn-index",
                "snippet": "The index fell 0.91%."
            }],
            "total_results": 1,
            "page": 0
        }))
        .into_response(),
    }
}

async fn start(home: &std::path::Path, key: Option<&str>) -> (ToolHarness, TinyFish) {
    let mock = TinyFish::default();
    let url = serve(
        Router::new()
            .route("/search", get(tinyfish))
            .with_state(mock.clone()),
    )
    .await;
    let h = ToolHarness::start_with_credentials(
        home,
        |config| {
            config.tinyfish_search_endpoint = format!("{url}/search");
            config.security.allowed_external_hosts = vec!["127.0.0.1".to_owned()];
        },
        |credentials| credentials.tinyfish_api_key = key.map(str::to_owned),
    )
    .await;
    (h, mock)
}

fn queries(tinyfish: &TinyFish) -> Vec<String> {
    tinyfish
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

/// Tool names offered by each recorded LLM request from `from` on.
fn offered_from(h: &ToolHarness, from: usize) -> Vec<Vec<String>> {
    h.requests.lock().unwrap()[from..]
        .iter()
        .map(|request| {
            request["tools"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|tool| tool["function"]["name"].as_str().map(str::to_owned))
                .collect()
        })
        .collect()
}

fn offers_search(tools: &[String]) -> bool {
    tools.iter().any(|name| name == "web_search")
}

fn assert_loaded_through_refusal(h: &ToolHarness) {
    let offered = offered_from(h, 0);
    assert_eq!(offered.len(), 4, "{offered:?}");
    assert!(
        !offers_search(&offered[0]),
        "schema starts deferred: {offered:?}"
    );
    assert!(
        offers_search(&offered[1]),
        "discovery loads the schema: {offered:?}"
    );
    assert!(
        offers_search(&offered[2]) && offers_search(&offered[3]),
        "schema remains loaded for the turn: {offered:?}"
    );
    let requests = h.requests.lock().unwrap();
    assert_eq!(
        requests[1]["tools"], requests[2]["tools"],
        "loaded schemas after search"
    );
    assert_eq!(
        requests[1]["tools"], requests[3]["tools"],
        "loaded schemas after refusal"
    );
}

/// Loads `web_search` into the offered tools, which start without it each turn.
fn discover() -> (&'static str, Value) {
    ("tool_search", json!({"query": "web_search"}))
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
    let (h, tinyfish) = start(home.path(), Some(KEY)).await;

    let results = h
        .steps(
            "desktop",
            vec![
                vec![discover()],
                vec![search("vn-index today")],
                vec![search("vn-index again")],
            ],
        )
        .await;
    let result = content(&results[1]).to_owned();
    assert_loaded_through_refusal(&h);
    let second = content(&results[2]);
    assert!(
        second.contains("VN-Index closes at 1769"),
        "multiple web_search calls are allowed per turn: {second}"
    );
    // Search results are written outside the workspace.
    let parsed: Value = serde_json::from_str(outside_body(&result)).unwrap_or_default();
    assert_eq!(
        parsed["results"][0]["title"], "VN-Index closes at 1769",
        "{result}"
    );
    let hits = tinyfish.hits.lock().unwrap().clone();
    assert_eq!(
        hits,
        vec![
            ("vn-index today".to_owned(), KEY.to_owned()),
            ("vn-index again".to_owned(), KEY.to_owned()),
        ]
    );

    write_artifact(
        "web_search_endpoint.json",
        &json!({"result": parsed, "hits": hits}),
    );
}

#[tokio::test]
async fn a_rate_limited_search_does_not_shut_web_search_out_for_the_turn() {
    let home = tempfile::tempdir().expect("temp home");
    let (h, tinyfish) = start(home.path(), Some(KEY)).await;

    let results = h
        .steps(
            "desktop",
            vec![
                vec![discover()],
                vec![search("busy")],
                vec![search("again")],
            ],
        )
        .await;
    assert_loaded_through_refusal(&h);
    assert_eq!(results.len(), 3, "{results:?}");
    let limited = content(&results[1]);
    assert!(
        limited.starts_with("[tool_error:web_search] rate_limited: HTTP 429"),
        "{limited}"
    );
    assert!(
        limited.contains("\nNext: The service rate-limited this call."),
        "{limited}"
    );
    let retried = content(&results[2]);
    assert!(
        retried.contains("VN-Index closes at 1769"),
        "rate_limited should not shut out web_search for the rest of the turn: {retried}"
    );
    assert_eq!(
        queries(&tinyfish),
        ["busy", "again"],
        "a transient 429 allows a later search call in the same turn"
    );

    // Spans are written asynchronously.
    let spans = crate::support::eventually(|| search_spans(&h), |spans| spans.len() >= 2).await;
    let kinds: Vec<&Value> = spans
        .iter()
        .map(|span| &span["attributes"]["errorKind"])
        .collect();
    assert_eq!(kinds, [&json!("rate_limited"), &Value::Null], "{spans:?}");

    write_artifact(
        "web_search_rate_limited.json",
        &json!({"results": results, "tinyfish": queries(&tinyfish), "spans": spans}),
    );
}

#[tokio::test]
async fn each_failure_reaches_the_model_with_its_kind() {
    let home = tempfile::tempdir().expect("temp home");
    let (h, tinyfish) = start(home.path(), Some(KEY)).await;

    let locked = h
        .steps(
            "desktop",
            vec![
                vec![discover()],
                vec![search("locked")],
                vec![search("next")],
            ],
        )
        .await;
    let auth = content(&locked[1]);
    assert!(
        auth.starts_with("[tool_error:web_search] auth_failed: HTTP 401"),
        "{auth}"
    );
    assert!(auth.contains("\nNext: The service rejected"), "{auth}");
    assert!(
        content(&locked[2]).contains("it failed with auth_failed"),
        "{locked:?}"
    );

    let before_down = h.requests.lock().unwrap().len();
    let down = h
        .steps("desktop", vec![vec![discover()], vec![search("down")]])
        .await;
    let down = content(&down[1]).to_owned();
    let offered = offered_from(&h, before_down);
    assert!(
        !offers_search(&offered[0]),
        "a new turn starts deferred: {offered:?}"
    );
    assert!(
        offers_search(&offered[1]),
        "a new turn can load web_search again: {offered:?}"
    );
    assert!(
        offers_search(&offered[2]),
        "schema remains loaded through the new turn: {offered:?}"
    );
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
    let parsed: Value = serde_json::from_str(outside_body(&batch)).unwrap_or_default();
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
        queries(&tinyfish),
        ["locked", "down", "vn-index", "busy"],
        "a rate-limited batch stops sending queries"
    );

    write_artifact(
        "web_search_failure_kinds.json",
        &json!({"authFailed": locked, "unavailable": down, "batch": parsed,
                "tinyfish": queries(&tinyfish)}),
    );
}

#[tokio::test]
async fn a_missing_key_is_not_configured() {
    let home = tempfile::tempdir().expect("temp home");
    let (h, tinyfish) = start(home.path(), None).await;

    let result = h
        .tool("desktop", "web_search", json!({"query": "vn-index"}))
        .await;
    assert!(
        result.starts_with(
            "[tool_error:web_search] not_configured: no TinyFish API key is configured"
        ),
        "{result}"
    );
    assert!(
        result.contains("\nNext: The tool is not set up"),
        "{result}"
    );
    assert!(queries(&tinyfish).is_empty());

    write_artifact("web_search_not_configured.json", &json!({"result": result}));
}
