use std::sync::{Arc, Mutex};

use axum::{
    body::Body,
    extract::{Json, State},
    http::{header, Response, StatusCode},
    routing::post,
    Router,
};
use rushdino_common::models::{Message, Role};
use rushdino_providers::{CompletionsProvider, Provider};
use serde_json::{json, Value};

use crate::{
    engine::AgentConfig,
    react_loop::run_react_loop_bounded,
    tool_registry::{SessionToolContext, ToolRegistry},
};

#[derive(Clone)]
struct ProviderStub {
    requests: Arc<Mutex<Vec<Value>>>,
}

/// Answers every request with a final reply that omits usage.
async fn complete(State(stub): State<ProviderStub>, Json(request): Json<Value>) -> Response<Body> {
    stub.requests.lock().expect("request log").push(request);
    let choice = json!({
        "index": 0,
        "delta": {"content": "done"},
        "finish_reason": "stop"
    });
    let body = format!("data: {}\n\ndata: [DONE]\n\n", json!({"choices": [choice]}));
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/event-stream")
        .body(Body::from(body))
        .expect("mock response")
}

async fn mock_provider() -> (
    Arc<Provider>,
    Arc<Mutex<Vec<Value>>>,
    tokio::task::JoinHandle<()>,
) {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock provider");
    let address = listener.local_addr().expect("mock provider address");
    let app = Router::new()
        .route("/chat/completions", post(complete))
        .with_state(ProviderStub {
            requests: requests.clone(),
        });
    let task = tokio::spawn(async move {
        axum::serve(listener, app)
            .await
            .expect("serve mock provider");
    });
    let provider = Provider::Ollama(CompletionsProvider::new(
        format!("http://{address}"),
        "test-model".to_owned(),
        None,
        None,
    ));
    (Arc::new(provider), requests, task)
}

#[tokio::test]
async fn bounded_react_loop_reports_usage_without_inventing_it() {
    let (provider, requests, server) = mock_provider().await;
    let result = run_react_loop_bounded(
        provider,
        Arc::new(ToolRegistry::new()),
        Arc::new(SessionToolContext::new(Vec::new())),
        vec![Message::new(
            "input",
            Role::User,
            "a long prompt ".repeat(100),
        )],
        &AgentConfig {
            turn_delay_ms: 0,
            ..AgentConfig::default()
        },
        None,
        None,
    )
    .await;
    server.abort();
    assert_eq!(requests.lock().expect("request log").len(), 1);
    let (response, _, _, usage) = result.expect("session completes without usage metadata");
    assert_eq!(response.content, "done");
    assert_eq!(
        usage, None,
        "omitted usage must not become a fabricated token count"
    );
}
