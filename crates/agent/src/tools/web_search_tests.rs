use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

use axum::{
    body::Body,
    extract::Query,
    http::{HeaderMap, StatusCode},
    routing::get,
    Router,
};
use futures::stream;
use serde_json::json;
use tokio::net::TcpListener;
use tokio::sync::Notify;

use super::*;
use crate::tool_contract::Tool;
use rushdino_common::AppError;

async fn spawn_server(app: Router) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{addr}"), task)
}

#[tokio::test]
async fn search_attributes_only_dispatched_requests_to_the_bot() {
    use crate::tracing::{context::TraceContext, scope, store::TraceStore};

    let home = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&home.path().join("data.db"))
            .await
            .unwrap(),
    );
    sqlx::query(
        "INSERT INTO bots (id,slug) VALUES ('11111111-1111-4111-8111-111111111111','scout')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    let account: String = sqlx::query_scalar("SELECT id FROM bots WHERE slug='scout'")
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    let trace = TraceContext::new(
        TraceStore::new(pool.clone(), vec![], 2000, 32),
        "trace",
        None,
        "openai",
        "test",
        "oauth",
        None,
    );
    trace.bind_bot_account(&account, &account);
    let app = Router::new().route("/", get(|| async { r#"{"results":[]}"# }));
    let (base, server) = spawn_server(app).await;
    let unconfigured = WebSearchTool::new(base.clone(), None);
    assert!(
        scope::within(Some(&trace), unconfigured.execute(json!({"query": "test"})))
            .await
            .is_err()
    );
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM trace_bot_services")
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    assert_eq!(count, 0);

    let tool = WebSearchTool::new(base, Some("test-key".into()))
        .with_allowed_hosts(vec!["127.0.0.1".into()])
        .with_min_interval(Duration::ZERO);
    scope::within(Some(&trace), tool.execute(json!({"query": "test"})))
        .await
        .unwrap();
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT account_id, service_key FROM trace_bot_services WHERE trace_id='trace'",
    )
    .fetch_all(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(rows, vec![(account, "service:tinyfish".into())]);
    server.abort();
}

#[tokio::test]
async fn web_search_rejects_oversized_streaming_response_before_json_parse() {
    let app = Router::new().route(
        "/search",
        get(|| async {
            let chunk = vec![b'a'; 1024];
            let chunks = stream::iter((0..16).map(move |_| Ok::<_, std::io::Error>(chunk.clone())));
            (StatusCode::OK, Body::from_stream(chunks))
        }),
    );
    let (base, server) = spawn_server(app).await;
    let tool = WebSearchTool::new(format!("{base}/search"), Some("secret-key".into()))
        .with_allowed_hosts(vec!["127.0.0.1".into()])
        .with_min_interval(Duration::ZERO)
        .with_max_response_bytes(4096);

    let err = tool
        .execute(json!({ "query": "rushdino" }))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("exceeded max 4096 bytes"), "{err}");
    server.abort();
}

#[tokio::test]
async fn web_search_does_not_follow_redirects_or_leak_api_key() {
    let redirected_hits = Arc::new(AtomicUsize::new(0));
    let hits_clone = redirected_hits.clone();
    let app = Router::new()
        .route(
            "/search",
            get(|| async { (StatusCode::FOUND, [("location", "/elsewhere")], "") }),
        )
        .route(
            "/elsewhere",
            get(move |headers: HeaderMap| {
                let hits = hits_clone.clone();
                async move {
                    if headers.contains_key("x-api-key") {
                        hits.fetch_add(1, Ordering::SeqCst);
                    }
                    (StatusCode::OK, r#"{"results":[]}"#)
                }
            }),
        );
    let (base, server) = spawn_server(app).await;
    let tool = WebSearchTool::new(format!("{base}/search"), Some("secret-key".into()))
        .with_allowed_hosts(vec!["127.0.0.1".into()])
        .with_min_interval(Duration::ZERO);

    let err = tool
        .execute(json!({ "query": "rushdino" }))
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::ProviderFailed(_)), "{err}");
    assert_eq!(redirected_hits.load(Ordering::SeqCst), 0);
    server.abort();
}

#[tokio::test]
async fn web_search_releases_rate_limit_mutex_before_network_io() {
    let release_first = Arc::new(Notify::new());
    let first_entered = Arc::new(Notify::new());
    let release_clone = release_first.clone();
    let entered_clone = first_entered.clone();
    let second_completed = Arc::new(AtomicUsize::new(0));
    let second_clone = second_completed.clone();

    let app = Router::new().route(
        "/search",
        get(
            move |Query(params): Query<std::collections::HashMap<String, String>>| {
                let release = release_clone.clone();
                let entered = entered_clone.clone();
                let second = second_clone.clone();
                async move {
                    if params.get("query").map(String::as_str) == Some("slow") {
                        entered.notify_one();
                        release.notified().await;
                    } else {
                        second.fetch_add(1, Ordering::SeqCst);
                    }
                    (StatusCode::OK, r#"{"results":[]}"#)
                }
            },
        ),
    );
    let (base, server) = spawn_server(app).await;
    let tool = Arc::new(
        WebSearchTool::new(format!("{base}/search"), Some("secret-key".into()))
            .with_allowed_hosts(vec!["127.0.0.1".into()])
            .with_min_interval(Duration::from_millis(10))
            .with_request_timeout(Duration::from_secs(2)),
    );

    let slow_tool = tool.clone();
    let slow_task = tokio::spawn(async move {
        slow_tool.execute(json!({ "query": "slow" })).await.unwrap();
    });
    first_entered.notified().await;

    // If `last_request` were held across `.send()`, this second request would deadlock waiting on `slow`.
    tokio::time::timeout(
        Duration::from_millis(500),
        tool.execute(json!({ "query": "fast" })),
    )
    .await
    .expect("rate-limit mutex must not be held during network I/O")
    .unwrap();
    assert_eq!(second_completed.load(Ordering::SeqCst), 1);

    release_first.notify_one();
    slow_task.await.unwrap();
    server.abort();
}

#[tokio::test]
async fn web_search_sends_tinyfish_header_and_parses_results() {
    let seen_key = Arc::new(tokio::sync::Mutex::new(None::<String>));
    let seen_query = Arc::new(tokio::sync::Mutex::new(None::<String>));
    let key_slot = seen_key.clone();
    let query_slot = seen_query.clone();

    let app = Router::new().route(
        "/",
        get(
            move |headers: HeaderMap, Query(params): Query<std::collections::HashMap<String, String>>| {
                let key_slot = key_slot.clone();
                let query_slot = query_slot.clone();
                async move {
                    *key_slot.lock().await = headers
                        .get("x-api-key")
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_owned);
                    *query_slot.lock().await = params.get("query").cloned();
                    (
                        StatusCode::OK,
                        r#"{
                            "query": "rust async",
                            "results": [
                                {"position": 1, "title": "First", "url": "https://one.test", "snippet": "First snippet", "date": "2026-12-01"},
                                {"position": 2, "title": "Second", "url": "https://two.test", "snippet": "Second snippet"},
                                {"position": 3, "title": "Third", "url": "https://three.test", "snippet": "Third snippet"}
                            ],
                            "total_results": 3,
                            "page": 0
                        }"#,
                    )
                }
            },
        ),
    );

    let (base, server) = spawn_server(app).await;
    let tool = WebSearchTool::new(base, Some("tf-secret-key".into()))
        .with_allowed_hosts(vec!["127.0.0.1".into()])
        .with_min_interval(Duration::ZERO);

    let output: Value = serde_json::from_str(
        &tool
            .execute(json!({ "query": "rust async", "max_results": 2 }))
            .await
            .unwrap(),
    )
    .unwrap();

    assert_eq!(seen_key.lock().await.as_deref(), Some("tf-secret-key"));
    assert_eq!(seen_query.lock().await.as_deref(), Some("rust async"));
    assert_eq!(output["count"], 2);
    assert_eq!(
        output["results"],
        json!([
            {
                "title": "First",
                "url": "https://one.test",
                "snippet": "First snippet",
                "date": "2026-12-01"
            },
            {
                "title": "Second",
                "url": "https://two.test",
                "snippet": "Second snippet"
            }
        ])
    );
    server.abort();
}
