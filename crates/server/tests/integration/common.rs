#![allow(dead_code)]

use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

use async_trait::async_trait;
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode, header},
};
use rushdino_agent::provider::types::{ChatChunk, ChatRequest, Usage};
use rushdino_agent::{react_loop::ModelClient, session::SessionStore};
use rushdino_common::security::hmac::{canonical_message, compute_hmac};
use rushdino_common::{Result, models::ToolCall};
use rushdino_server::{AppState, build_router, http::auth::decode_secret};
use serde_json::Value;
use tokio::sync::mpsc;
use tower::ServiceExt;
use uuid::Uuid;

pub(crate) const TEST_SECRET: &str =
    "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

pub(crate) struct TempDir(pub(crate) PathBuf);

impl TempDir {
    pub(crate) fn new(label: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("rushdino-server-{label}-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(crate) struct MockModel {
    replies: Mutex<VecDeque<ChatChunk>>,
    requests: Mutex<Vec<ChatRequest>>,
}

impl MockModel {
    pub(crate) fn new(replies: Vec<ChatChunk>) -> Arc<Self> {
        Arc::new(Self {
            replies: Mutex::new(replies.into()),
            requests: Mutex::new(Vec::new()),
        })
    }

    pub(crate) fn recorded_requests(&self) -> Vec<ChatRequest> {
        self.requests.lock().unwrap().clone()
    }
}

#[async_trait]
impl ModelClient for MockModel {
    async fn stream(&self, request: ChatRequest) -> Result<mpsc::Receiver<ChatChunk>> {
        self.requests.lock().unwrap().push(request);
        let chunk = self
            .replies
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected model call");
        let (tx, rx) = mpsc::channel(1);
        tx.send(chunk).await.unwrap();
        Ok(rx)
    }
}

pub(crate) fn text_chunk(text: &str) -> ChatChunk {
    ChatChunk {
        delta: text.into(),
        usage: Some(Usage {
            prompt_tokens: 10,
            completion_tokens: 5,
            total_tokens: 15,
            ..Default::default()
        }),
        finish_reason: Some("stop".into()),
        ..ChatChunk::end()
    }
}

pub(crate) fn tool_chunk(id: &str, name: &str, args: Value) -> ChatChunk {
    ChatChunk {
        tool_calls: vec![ToolCall {
            id: id.into(),
            name: name.into(),
            arguments: args,
        }],
        usage: Some(Usage::default()),
        finish_reason: Some("tool_calls".into()),
        ..ChatChunk::end()
    }
}

pub(crate) fn signed_request_with_nonce(
    method: Method,
    path: &str,
    body: Option<Value>,
    nonce: &str,
) -> Request<Body> {
    let bytes = body
        .map(|v| serde_json::to_vec(&v).unwrap())
        .unwrap_or_default();
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let msg = canonical_message(ts, nonce, method.as_str(), path, &bytes);
    let sig = compute_hmac(&decode_secret(TEST_SECRET), &msg);
    let auth_value = format!("HMAC-SHA256 {ts}.{nonce}.{sig}");

    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header(header::AUTHORIZATION, auth_value);
    if !bytes.is_empty() {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
    }
    builder.body(Body::from(bytes)).unwrap()
}

pub(crate) fn signed_request(method: Method, path: &str, body: Option<Value>) -> Request<Body> {
    let nonce = Uuid::new_v4().to_string();
    signed_request_with_nonce(method, path, body, &nonce)
}

pub(crate) async fn send_json(app: &Router, req: Request<Body>) -> (StatusCode, Value) {
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let body = to_bytes(res.into_body(), 1024 * 1024).await.unwrap();
    let json = serde_json::from_slice(&body).unwrap_or(Value::Null);
    (status, json)
}

pub(crate) async fn test_app(model: Option<Arc<dyn ModelClient>>) -> (Router, AppState, TempDir) {
    let tmp = TempDir::new("api");
    let store = SessionStore::connect("sqlite::memory:").await.unwrap();
    let state = AppState::for_test(store, tmp.0.clone(), model, TEST_SECRET)
        .await
        .unwrap();
    let app = build_router(state.clone());
    (app, state, tmp)
}
