//! A recorded LLM that turns a user message `{"tool": ..., "args": ...}` into
//! one call of that tool, and a signed server wired to it.
use std::{
    path::Path,
    sync::{Arc, Mutex},
};

use axum::{extract::State, routing::post, Json, Router};
use reqwest::Method;
use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};

use super::signed::{serve, Signed};

const SECRET: &str = "tool-llm-operator-secret";

pub type Requests = Arc<Mutex<Vec<Value>>>;

/// Requests without tools (Knowledge extraction) are answered with no facts
/// and not recorded.
async fn recorded_llm(State(requests): State<Requests>, Json(body): Json<Value>) -> String {
    if body["tools"].as_array().is_none_or(Vec::is_empty) {
        let chunk =
            json!({"choices": [{"index": 0, "delta": {"content": "[]"}, "finish_reason": "stop"}]});
        return format!("data: {chunk}\n\ndata: [DONE]\n\n");
    }
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    requests.lock().unwrap().push(body);
    let last = messages.last().cloned().unwrap_or_default();
    let content = last["content"].as_str().unwrap_or_default();
    let call: Option<Value> = (last["role"] == "user")
        .then(|| {
            let start = content.find("{\"")?;
            let end = content.rfind('}')?;
            serde_json::from_str(&content[start..=end]).ok()
        })
        .flatten();
    let chunk = match call {
        Some(call) => json!({"choices": [{"index": 0, "delta": {"tool_calls": [{
            "index": 0,
            "id": format!("call_{}", uuid::Uuid::new_v4().simple()),
            "type": "function",
            "function": {"name": call["tool"], "arguments": call["args"].to_string()},
        }]}, "finish_reason": "tool_calls"}]}),
        None => {
            json!({"choices": [{"index": 0, "delta": {"content": "done"}, "finish_reason": "stop"}]})
        }
    };
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

pub struct ToolHarness {
    pub api: Signed,
    pub requests: Requests,
}

impl ToolHarness {
    /// `configure` adjusts the config after the recorded provider is set.
    pub async fn start(home: &Path, configure: impl FnOnce(&mut AppConfig)) -> Self {
        let requests: Requests = Arc::default();
        let llm = serve(
            Router::new()
                .route("/v1/chat/completions", post(recorded_llm))
                .with_state(requests.clone()),
        )
        .await;
        rushdino_common::init::ensure_rushdino_dir_at(home).expect("home");
        let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("config");
        config.profiles = vec![ProviderProfile {
            id: "recorded".to_owned(),
            name: "recorded".to_owned(),
            provider_kind: Provider::Ollama,
            auth_method: AuthMethod::None,
            default_model: "recorded".to_owned(),
            base_url: Some(llm),
        }];
        config.default_profile_id = Some("recorded".to_owned());
        config.security.hmac_auth_enabled = true;
        configure(&mut config);
        let app = super::build_test_app(
            home,
            config,
            CredentialsConfig {
                api_secret: Some(SECRET.to_owned()),
                ..Default::default()
            },
        )
        .await;
        Self {
            api: Signed::new(serve(app).await, SECRET),
            requests,
        }
    }

    /// Runs one turn that calls `tool` and returns what the tool gave the model.
    pub async fn tool(&self, conversation: &str, tool: &str, args: Value) -> String {
        let message = json!({"tool": tool, "args": args}).to_string();
        let (status, run) = self
            .api
            .call(
                Method::POST,
                "/api/runs",
                Some(json!({"message": message, "conversationId": conversation})),
            )
            .await;
        assert!(status.is_success(), "{run}");
        let id = run["id"].as_str().expect("run id");
        let waited = self
            .api
            .get(&format!(
                "/api/runs/{id}/wait?timeoutMs=30000&requireTerminal=true"
            ))
            .await;
        assert_eq!(waited["state"], "completed", "{waited}");
        let requests = self.requests.lock().unwrap();
        requests
            .last()
            .and_then(|request| request["messages"].as_array())
            .and_then(|all| all.iter().rev().find(|m| m["role"] == "tool"))
            .and_then(|m| m["content"].as_str())
            .expect("tool result")
            .to_owned()
    }

    pub async fn create_project(&self, name: &str) -> (String, String) {
        let project = self.api.post("/api/projects", json!({"name": name})).await["id"]
            .as_str()
            .expect("project id")
            .to_owned();
        let conversation = self
            .api
            .post(&format!("/api/projects/{project}/conversations"), json!({}))
            .await["id"]
            .as_str()
            .expect("conversation id")
            .to_owned();
        (project, conversation)
    }
}
