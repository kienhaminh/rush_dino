//! `web_search` against a mock Brave endpoint.
//!
//! Failure modes this guards:
//! - `queries` is ignored and only one search runs;
//! - more than the batch limit reaches Brave;
//! - neither `query` nor `queries` is accepted silently;
//! - blank or duplicate queries are sent;
//! - batch requests fire concurrently and trip Brave's per-second limit;
//! - one failing query fails the whole batch;
//! - a plain `query` call changes its output shape.
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use axum::{
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use serde_json::{json, Value};

use super::WebSearchTool;
use crate::tool_registry::Tool;

type Seen = Arc<Mutex<Vec<(String, Instant)>>>;

async fn brave(State(seen): State<Seen>, Query(params): Query<Vec<(String, String)>>) -> Response {
    let q = params
        .iter()
        .find(|(key, _)| key == "q")
        .map(|(_, value)| value.clone())
        .unwrap_or_default();
    seen.lock().unwrap().push((q.clone(), Instant::now()));
    if q == "fails" {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    }
    Json(json!({"web": {"results": [
        {"title": format!("{q} result"), "url": format!("https://example.com/{q}"), "description": "d"}
    ]}}))
    .into_response()
}

async fn tool() -> (WebSearchTool, Seen) {
    let seen: Seen = Arc::default();
    let app = Router::new()
        .route("/search", get(brave))
        .with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let tool = WebSearchTool::new(format!("http://{addr}/search"), Some("key".to_owned()))
        .with_allowed_hosts(vec!["127.0.0.1".to_owned()])
        .with_min_interval(Duration::from_millis(150));
    (tool, seen)
}

async fn run(tool: &WebSearchTool, args: Value) -> Value {
    serde_json::from_str(&tool.execute(args).await.expect("search runs")).unwrap()
}

#[tokio::test]
async fn batch_runs_each_distinct_query_in_order_with_spacing() {
    let (tool, seen) = tool().await;
    let out = run(
        &tool,
        json!({"query": "rust", "queries": ["tokio", " ", "rust", "axum"], "maxResults": 3}),
    )
    .await;

    let searches = out["searches"].as_array().expect("batch shape");
    let queries: Vec<_> = searches
        .iter()
        .map(|s| s["query"].as_str().unwrap())
        .collect();
    assert_eq!(queries, ["rust", "tokio", "axum"]);
    assert!(searches.iter().all(|s| s["count"] == 1));
    assert_eq!(
        searches[1]["results"][0]["url"],
        "https://example.com/tokio"
    );

    let seen = seen.lock().unwrap();
    assert_eq!(
        seen.iter().map(|(q, _)| q.as_str()).collect::<Vec<_>>(),
        queries
    );
    for pair in seen.windows(2) {
        let gap = pair[1].1 - pair[0].1;
        assert!(gap >= Duration::from_millis(140), "requests {gap:?} apart");
    }
}

#[tokio::test]
async fn one_failing_query_keeps_the_rest() {
    let (tool, _) = tool().await;
    let out = run(&tool, json!({"queries": ["ok", "fails", "also"]})).await;
    let searches = out["searches"].as_array().unwrap();
    assert_eq!(searches.len(), 3);
    assert_eq!(searches[0]["count"], 1);
    assert!(searches[1]["error"].as_str().unwrap().contains("429"));
    assert!(searches[1].get("results").is_none());
    assert_eq!(searches[2]["count"], 1);
}

#[tokio::test]
async fn single_query_keeps_its_shape() {
    let (tool, _) = tool().await;
    let out = run(&tool, json!({"query": "rust"})).await;
    assert_eq!(out["query"], "rust");
    assert_eq!(out["count"], 1);
    assert!(out.get("searches").is_none());
}

#[tokio::test]
async fn rejects_missing_and_oversized_batches_before_calling_brave() {
    let (tool, seen) = tool().await;
    for args in [
        json!({}),
        json!({"queries": []}),
        json!({"queries": ["  "]}),
        json!({"queries": ["a", "b", "c", "d", "e", "f"]}),
    ] {
        let err = tool.execute(args.clone()).await.expect_err("rejected");
        assert!(err.to_string().contains("quer"), "{args}: {err}");
    }
    assert!(seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn schema_and_description_advertise_batching() {
    let (tool, _) = tool().await;
    let params = tool.parameters();
    assert_eq!(params["properties"]["queries"]["maxItems"], 5);
    assert!(params.get("required").is_none());
    assert!(tool.description().contains("queries"));
    assert_eq!(tool.max_calls_per_turn(), Some(1));
}
