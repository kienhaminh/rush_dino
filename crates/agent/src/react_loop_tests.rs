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

#[derive(Clone, Copy)]
enum Reply {
    ToolCall,
    FinalWithoutUsage,
}

#[derive(Clone)]
struct ProviderStub {
    requests: Arc<Mutex<Vec<Value>>>,
    reply: Reply,
}

async fn complete(State(stub): State<ProviderStub>, Json(request): Json<Value>) -> Response<Body> {
    stub.requests
        .lock()
        .expect("request log")
        .push(request.clone());
    let max_tokens = request["max_tokens"]
        .as_u64()
        .or_else(|| request["max_completion_tokens"].as_u64())
        .unwrap_or_default();
    let (delta, finish_reason) = match stub.reply {
        Reply::ToolCall => (
            json!({
                "tool_calls": [{
                    "index": 0,
                    "id": "call-1",
                    "type": "function",
                    "function": {"name": "missing_tool", "arguments": "{}"}
                }]
            }),
            "tool_calls",
        ),
        Reply::FinalWithoutUsage => (json!({"content": "done"}), "stop"),
    };
    let choice = json!({
        "index": 0,
        "delta": delta,
        "finish_reason": finish_reason
    });
    let mut body = format!("data: {}\n\n", json!({"choices": [choice]}));
    if matches!(stub.reply, Reply::ToolCall) {
        body.push_str(&format!(
            "data: {}\n\n",
            json!({"choices": [], "usage": {"prompt_tokens": 1, "completion_tokens": max_tokens, "total_tokens": max_tokens + 1}})
        ));
    }
    body.push_str("data: [DONE]\n\n");
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/event-stream")
        .body(Body::from(body))
        .expect("mock response")
}

async fn mock_provider(
    reply: Reply,
) -> (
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
            reply,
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
async fn bounded_react_loop_enforces_budget_without_inventing_usage() {
    for (name, reply, prompt, budget, expected_calls, completes) in [
        (
            "spent budget",
            Reply::ToolCall,
            "run one tool".to_owned(),
            1_024,
            1,
            false,
        ),
        (
            "oversized prompt",
            Reply::FinalWithoutUsage,
            "a long prompt ".repeat(100),
            1,
            0,
            false,
        ),
        (
            "missing usage",
            Reply::FinalWithoutUsage,
            "answer briefly".to_owned(),
            1_024,
            1,
            true,
        ),
    ] {
        let (provider, requests, server) = mock_provider(reply).await;
        let result = run_react_loop_bounded(
            provider,
            Arc::new(ToolRegistry::new()),
            Arc::new(SessionToolContext::new(Vec::new())),
            vec![Message::new("input", Role::User, prompt)],
            &AgentConfig {
                turn_delay_ms: 0,
                ..AgentConfig::default()
            },
            budget,
            None,
            None,
        )
        .await;
        server.abort();
        assert_eq!(
            requests.lock().expect("request log").len(),
            expected_calls,
            "{name}"
        );
        if completes {
            let (response, _, _, usage) = result.expect("session completes without usage metadata");
            assert_eq!(response.content, "done");
            assert_eq!(
                usage, None,
                "omitted usage must not become a fabricated token count"
            );
        } else {
            assert!(
                matches!(result, Err(rushdino_common::AppError::BudgetExceeded(_))),
                "{name}"
            );
        }
    }
}
