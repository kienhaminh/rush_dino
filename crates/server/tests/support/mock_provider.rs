//! Mock OpenAI-compatible provider and seeded Project conversations for HTTP E2E tests.
//!
//! The mock records every request body. A last user message `call <tool> <json args>` gets that
//! tool call back; every other request gets `content` as one completion.
use super::{signed, signed::Signed};

use std::{
    path::Path,
    sync::{Arc, Mutex},
};

use axum::{
    extract::State,
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};

const SECRET: &str = "mock-provider-operator-secret";
const MODEL: &str = "gpt-6-astra";

type Requests = Arc<Mutex<Vec<Value>>>;

#[derive(Clone)]
pub struct Mock {
    pub requests: Requests,
    pub content: Arc<Mutex<String>>,
}

impl Mock {
    pub fn new(content: String) -> Self {
        Self {
            requests: Arc::default(),
            content: Arc::new(Mutex::new(content)),
        }
    }
}

/// Splits a mock-protocol `call <tool> <args>` message into tool name and raw arguments.
pub fn parse_call(text: &str) -> Option<(&str, &str)> {
    text.strip_prefix("call ")?.split_once(' ')
}

fn tool_call(body: &Value) -> Option<(String, String)> {
    let last = body["messages"].as_array()?.last()?;
    if last["role"] != "user" {
        return None;
    }
    let text = match &last["content"] {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part["text"].as_str())
            .collect(),
        _ => return None,
    };
    let (tool, args) = parse_call(&text)?;
    Some((tool.to_owned(), args.to_owned()))
}

async fn completions(State(mock): State<Mock>, Json(body): Json<Value>) -> Response {
    let call = tool_call(&body);
    mock.requests.lock().unwrap().push(body);
    let chunk = match call {
        Some((name, arguments)) => json!({"choices": [{"index": 0, "delta": {"tool_calls": [{
            "index": 0, "id": format!("call_{}", uuid::Uuid::new_v4().simple()), "type": "function",
            "function": {"name": name, "arguments": arguments},
        }]}, "finish_reason": "tool_calls"}]}),
        None => {
            let content = mock.content.lock().unwrap().clone();
            json!({"choices": [{"index": 0, "delta": {"content": content}, "finish_reason": "stop"}]})
        }
    };
    let usage = json!({"choices": [], "usage": {"prompt_tokens": 100, "completion_tokens": 50, "total_tokens": 150}});
    format!("data: {chunk}\n\ndata: {usage}\n\ndata: [DONE]\n\n").into_response()
}

async fn responses(State(mock): State<Mock>, Json(body): Json<Value>) -> Response {
    mock.requests.lock().unwrap().push(body);
    let content = mock.content.lock().unwrap().clone();
    let delta = json!({"type": "response.output_text.delta", "delta": content});
    let completed = json!({"type": "response.completed", "response": {"usage": {
        "input_tokens": 100, "output_tokens": 50, "total_tokens": 150
    }}});
    format!("data: {delta}\n\ndata: {completed}\n\n").into_response()
}

fn test_config(home: &Path, llm: &str) -> AppConfig {
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("create test home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    config.profiles = vec![ProviderProfile {
        id: "mock-provider".to_owned(),
        name: "mock-provider".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some(format!("{llm}/v1")),
    }];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "mock-provider".to_owned(),
        model: MODEL.to_owned(),
    });
    config
}

pub async fn setup(home: &Path, mock: Mock) -> (Signed, sqlx::SqlitePool) {
    let (api, state) = setup_with_state(home, mock).await;
    (api, state.pool().as_ref().clone())
}

/// [`setup`] that also returns the server state, for tests that reach the engine.
pub async fn setup_with_state(home: &Path, mock: Mock) -> (Signed, rushdino_server::AppState) {
    let llm = signed::serve(
        Router::new()
            .route("/v1/chat/completions", post(completions))
            .route("/v1/responses", post(responses))
            .with_state(mock),
    )
    .await;
    let config = test_config(home, &llm);
    let (app, state) = super::build_test_app_with_state(
        home,
        config,
        CredentialsConfig {
            api_secret: Some(SECRET.to_owned()),
            profiles: [(
                "mock-provider".to_owned(),
                ProfileSecrets {
                    api_key: Some("mock-provider-test-key".to_owned()),
                    ..Default::default()
                },
            )]
            .into_iter()
            .collect(),
            ..Default::default()
        },
    )
    .await;
    (Signed::new(signed::serve(app).await, SECRET), state)
}

pub async fn seed_project_conversation(
    pool: &sqlx::SqlitePool,
    project_id: &str,
    title: &str,
) -> String {
    let conversation_id = uuid::Uuid::new_v4().to_string();
    let now = chrono::Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT INTO conversations (id,title,kind,owner_id,source,project_id,created_at,updated_at) \
         VALUES (?1,?2,'user','local','desktop',?3,?4,?4)",
    )
    .bind(&conversation_id)
    .bind(title)
    .bind(project_id)
    .bind(now)
    .execute(pool)
    .await
    .expect("seed Project-owned user conversation");
    conversation_id
}

pub async fn project_conversation(
    api: &Signed,
    pool: &sqlx::SqlitePool,
    name: &str,
) -> (String, String) {
    let project = api.post("/api/projects", json!({"name": name})).await;
    let project_id = project["id"].as_str().expect("project id").to_owned();
    let conversation_id = seed_project_conversation(pool, &project_id, name).await;
    (project_id, conversation_id)
}
