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

async fn spawn_server(app: Router) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{addr}"), task)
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
                    if headers.contains_key("x-subscription-token") {
                        hits.fetch_add(1, Ordering::SeqCst);
                    }
                    (StatusCode::OK, r#"{"web":{"results":[]}}"#)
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
        get(move |Query(params): Query<std::collections::HashMap<String, String>>| {
            let release = release_clone.clone();
            let entered = entered_clone.clone();
            let second = second_clone.clone();
            async move {
                if params.get("q").map(String::as_str) == Some("slow") {
                    entered.notify_one();
                    release.notified().await;
                } else {
                    second.fetch_add(1, Ordering::SeqCst);
                }
                (StatusCode::OK, r#"{"web":{"results":[]}}"#)
            }
        }),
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
        slow_tool
            .execute(json!({ "query": "slow" }))
            .await
            .unwrap();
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
