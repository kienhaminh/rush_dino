//! Failure case: a turn that keeps repeating the same tool call is stopped by the loop guard.
//! It fails the run and makes no extra summary request (ADR 0101), so no invented final answer
//! reaches the operator.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::{extract::State, routing::post, Json, Router};
use rushdino_agent::{
    react_loop::run_react_loop,
    tool_registry::{SessionToolContext, Tool, ToolRegistry},
    AgentConfig,
};
use rushdino_common::models::{Message, Role};
use rushdino_providers::{types::ProviderConfig, ProviderService};
use serde_json::{json, Value};
use tokio::net::TcpListener;

struct FakeTool(&'static str);

#[async_trait]
impl Tool for FakeTool {
    fn name(&self) -> &str {
        self.0
    }

    fn description(&self) -> &str {
        "File fixture for the loop-stall test."
    }

    fn parameters(&self) -> Value {
        json!({"type": "object", "properties": {"path": {"type": "string"}}})
    }

    async fn execute(&self, _args: Value) -> rushdino_common::Result<String> {
        Ok("- eggs\n- milk\n".to_owned())
    }
}

#[derive(Clone)]
struct Script {
    /// Tool calls answered in order while the request offers tools; the last repeats.
    calls: Arc<Vec<&'static str>>,
    requests: Arc<Mutex<Vec<Value>>>,
}

async fn completions(State(script): State<Script>, Json(body): Json<Value>) -> String {
    let index = {
        let mut requests = script.requests.lock().unwrap();
        requests.push(body.clone());
        requests.len() - 1
    };
    let chunk = if body["tools"].is_array() {
        let name = script.calls[index.min(script.calls.len() - 1)];
        json!({"choices":[{"index":0,"delta":{"tool_calls":[{
            "index":0,"id":format!("call-{index}"),"type":"function",
            "function":{"name":name,"arguments":json!({"path":"/tmp/todo.md"}).to_string()}
        }]},"finish_reason":"tool_calls"}]})
    } else {
        json!({"choices":[{"index":0,"delta":{"content":"I added bread to the list."},"finish_reason":"stop"}]})
    };
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

async fn run(calls: Vec<&'static str>) -> (rushdino_common::Result<()>, Vec<Value>) {
    let script = Script {
        calls: Arc::new(calls),
        requests: Arc::new(Mutex::new(Vec::new())),
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = Router::new()
        .route("/v1/chat/completions", post(completions))
        .with_state(script.clone());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let provider = Arc::new(
        ProviderService::from_config(&ProviderConfig::OpenRouter {
            model: "loop-stall-model".to_owned(),
            api_key: "fixture-key".to_owned(),
            base_url: Some(format!("http://{address}/v1")),
        })
        .unwrap(),
    );
    let registry = Arc::new(ToolRegistry::new());
    for name in ["read", "write"] {
        registry.insert(Arc::new(FakeTool(name)));
    }
    let session = Arc::new(SessionToolContext::new(registry.enabled_tools()));
    let config = AgentConfig {
        ..AgentConfig::default()
    };
    let outcome = run_react_loop(
        provider,
        registry,
        session,
        vec![Message::new("ask", Role::User, "Add bread to that list.")],
        &config,
        None,
        None,
        None,
    )
    .await
    .map(|_| ());
    server.abort();
    let requests = script.requests.lock().unwrap().clone();
    (outcome, requests)
}

#[tokio::test]
async fn a_stalled_read_loop_fails_the_run_without_a_summary_request() {
    let (outcome, requests) = run(vec!["read"]).await;

    let error = outcome.expect_err("the stalled turn fails");
    assert!(error.to_string().contains("repeated tool calls"), "{error}");
    assert!(
        requests.iter().all(|request| request["tools"].is_array()),
        "every request offered tools; none was a tool-free wrap-up"
    );
}
