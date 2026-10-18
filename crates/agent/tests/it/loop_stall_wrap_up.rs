//! Failure cases: after the loop guard stops a turn that only read a file, the
//! tool-free wrap-up request does not say that no `write` or `edit` succeeded,
//! so the model reports an edit it never made; or the notice leaks into the
//! persisted transcript; or it denies a write that did succeed.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::{extract::State, routing::post, Json, Router};
use rushdino_agent::{
    react_loop::run_react_loop,
    tool_registry::{SessionToolContext, Tool, ToolRegistry},
    AgentConfig,
};
use rushdino_common::{
    config::ToolSelection,
    models::{Message, Role},
};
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
        "File fixture for the loop-stall wrap-up."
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

async fn run(calls: Vec<&'static str>) -> (Vec<Value>, Vec<Message>) {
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
        ProviderService::from_config(&ProviderConfig::Ollama {
            base_url: format!("http://{address}/v1"),
            model: "wrap-up-model".to_owned(),
            api_key: None,
        })
        .unwrap(),
    );
    let registry = Arc::new(ToolRegistry::new());
    for name in ["read", "write"] {
        registry.insert(Arc::new(FakeTool(name)));
    }
    let session = Arc::new(SessionToolContext::new(registry.enabled_tools()));
    let config = AgentConfig {
        tool_selection: ToolSelection::Agent,
        ..AgentConfig::default()
    };
    let (_, transcript, _) = run_react_loop(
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
    .expect("the turn wraps up");
    server.abort();
    let requests = script.requests.lock().unwrap().clone();
    (requests, transcript)
}

fn wrap_up_text(requests: &[Value]) -> String {
    let wrap_up = requests.last().expect("wrap-up request");
    assert!(wrap_up["tools"].is_null(), "the wrap-up offers no tools");
    wrap_up["messages"].to_string()
}

#[tokio::test]
async fn a_stalled_read_loop_wraps_up_knowing_nothing_was_written() {
    let (requests, transcript) = run(vec!["read"]).await;

    let wrap_up = wrap_up_text(&requests);
    assert!(
        wrap_up.contains("No `write` or `edit` call succeeded this turn"),
        "{wrap_up}"
    );
    assert!(
        transcript.iter().all(|message| !message
            .content
            .contains("No `write` or `edit` call succeeded")),
        "the notice stays out of the persisted transcript"
    );
}

#[tokio::test]
async fn a_stalled_turn_after_a_write_names_the_write_that_succeeded() {
    let (requests, _) = run(vec!["write", "read"]).await;

    let wrap_up = wrap_up_text(&requests);
    assert!(
        !wrap_up.contains("No `write` or `edit` call succeeded"),
        "{wrap_up}"
    );
    assert!(wrap_up.contains("`write` succeeded 1 time"), "{wrap_up}");
}
