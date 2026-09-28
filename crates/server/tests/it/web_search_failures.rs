//! `web_search` against a local Brave stand-in.
//!
//! - The tool calls the configured `brave_search_endpoint` with the stored key.
//!
//! Failure modes this guards:
//! - the endpoint stays hard-coded to Brave, so the configured one is never called;
//! - the key is not sent, or a private test host is refused despite `allowed_external_hosts`.
//!
//! Writes `web_search_endpoint.json` to `$CARGO_TARGET_TMPDIR`.
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use axum::{
    extract::{Query, State},
    http::HeaderMap,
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
    brave.hits.lock().unwrap().push((query, token));
    Json(json!({"web": {"results": [{
        "title": "VN-Index closes at 1769",
        "url": "https://example.com/vn-index",
        "description": "The index fell 0.91%."
    }]}}))
    .into_response()
}

async fn start(home: &std::path::Path) -> (ToolHarness, Brave) {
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
        |credentials| credentials.brave_api_key = Some(KEY.to_owned()),
    )
    .await;
    (h, mock)
}

fn hits(brave: &Brave) -> Vec<(String, String)> {
    brave.hits.lock().unwrap().clone()
}

#[tokio::test]
async fn web_search_calls_the_configured_endpoint() {
    let home = tempfile::tempdir().expect("temp home");
    let (h, brave) = start(home.path()).await;

    let result = h
        .tool("desktop", "web_search", json!({"query": "vn-index today"}))
        .await;
    let parsed: Value = serde_json::from_str(&result).unwrap_or_default();
    assert_eq!(
        parsed["results"][0]["title"], "VN-Index closes at 1769",
        "{result}"
    );
    assert_eq!(
        hits(&brave),
        vec![("vn-index today".to_owned(), KEY.to_owned())]
    );

    write_artifact(
        "web_search_endpoint.json",
        &json!({"result": parsed, "hits": hits(&brave)}),
    );
}
