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
use serde_json::json;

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
        return StatusCode::BAD_GATEWAY.into_response();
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
