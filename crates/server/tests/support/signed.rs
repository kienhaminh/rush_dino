//! HMAC-signed HTTP client for a server bound to a real port.
use std::time::Duration;

use axum::Router;
use rushdino_security::auth_hmac::{canonical_message, compute_hmac};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::{sync::oneshot, task::JoinHandle};

pub async fn serve(app: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
    format!("http://{addr}")
}

pub struct OwnedServer {
    pub base: String,
    shutdown: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<()>>,
}

impl OwnedServer {
    pub async fn start(app: Router) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let (shutdown, stopped) = oneshot::channel();
        let task = tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async {
                    let _ = stopped.await;
                })
                .await
                .expect("serve");
        });
        Self {
            base: format!("http://{addr}"),
            shutdown: Some(shutdown),
            task: Some(task),
        }
    }

    pub async fn stop(&mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        if let Some(task) = self.task.take() {
            task.await.expect("server task");
        }
    }
}

impl Drop for OwnedServer {
    fn drop(&mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
    }
}

/// `app` with every request that carries no caller token or task credential signed as the
/// operator, the way the CLI signs; a signature the test made with another secret is replaced.
pub fn sign_as_operator(app: Router, secret: Vec<u8>) -> Router {
    use axum::{body::Body, extract::Request, middleware::Next};
    app.layer(axum::middleware::from_fn(
        move |request: Request, next: Next| {
            let secret = secret.clone();
            async move {
                let headers = request.headers();
                if headers.contains_key(rushdino_agent::caller_tokens::CALLER_TOKEN_HEADER)
                    || headers.contains_key("x-rushdino-task-token")
                {
                    return next.run(request).await;
                }
                let (mut parts, body) = request.into_parts();
                let bytes = axum::body::to_bytes(body, usize::MAX)
                    .await
                    .expect("buffer test request body");
                let value =
                    authorization_with(&secret, parts.method.as_str(), parts.uri.path(), &bytes);
                parts
                    .headers
                    .insert("authorization", value.parse().expect("header value"));
                next.run(Request::from_parts(parts, Body::from(bytes)))
                    .await
            }
        },
    ))
}

pub fn authorization(secret: &str, method: &str, path: &str, body: &[u8]) -> String {
    // The server signs with a hex secret's bytes, as the CLI does.
    let key = hex::decode(secret).unwrap_or_else(|_| secret.as_bytes().to_vec());
    authorization_with(&key, method, path, body)
}

fn authorization_with(secret: &[u8], method: &str, path: &str, body: &[u8]) -> String {
    // The server signs the path without its query string.
    let path = path.split('?').next().unwrap_or(path);
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock after epoch")
        .as_secs();
    let nonce = uuid::Uuid::new_v4().to_string();
    let signature = compute_hmac(
        secret,
        &canonical_message(timestamp, &nonce, method, path, body),
    );
    format!("HMAC-SHA256 {timestamp}.{nonce}.{signature}")
}

/// The request path a server signs: no origin, no query string.
pub fn path_of(url: &str) -> String {
    let path = url.splitn(4, '/').nth(3).unwrap_or_default();
    format!("/{}", path.split('?').next().unwrap_or_default())
}

#[derive(Clone)]
pub struct Signed {
    pub base: String,
    secret: String,
    client: reqwest::Client,
}

impl Signed {
    pub fn new(base: String, secret: &str) -> Self {
        Self {
            base,
            secret: secret.to_owned(),
            client: reqwest::Client::new(),
        }
    }

    pub fn authorization(&self, method: &str, path: &str, body: &[u8]) -> String {
        authorization(&self.secret, method, path, body)
    }

    /// Sends a signed request and returns the status and JSON body without asserting.
    pub async fn call(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
    ) -> (reqwest::StatusCode, Value) {
        let url = format!("{}{path}", self.base);
        let bytes = body
            .as_ref()
            .map(|body| serde_json::to_vec(body).expect("serialize body"))
            .unwrap_or_default();
        let mut request = self.client.request(method.clone(), &url).header(
            "authorization",
            self.authorization(method.as_str(), &path_of(&url), &bytes),
        );
        if body.is_some() {
            request = request
                .header("content-type", "application/json")
                .body(bytes);
        }
        let response = request.send().await.expect("request");
        let status = response.status();
        (status, response.json().await.unwrap_or(Value::Null))
    }

    /// Like [`Self::call`], as the agent a caller token was issued for, unsigned (what the
    /// `rushdino` CLI sends from an agent's shell, ADR 0061).
    pub async fn call_as(
        &self,
        token: &str,
        method: reqwest::Method,
        path: &str,
        body: Value,
    ) -> (reqwest::StatusCode, Value) {
        let url = format!("{}{path}", self.base);
        let bytes = serde_json::to_vec(&body).expect("serialize body");
        let response = self
            .client
            .request(method.clone(), &url)
            .header(rushdino_agent::caller_tokens::CALLER_TOKEN_HEADER, token)
            .header("content-type", "application/json")
            .body(bytes)
            .send()
            .await
            .expect("request");
        let status = response.status();
        (status, response.json().await.unwrap_or(Value::Null))
    }

    pub async fn get(&self, path: &str) -> Value {
        let (status, body) = self.call(reqwest::Method::GET, path, None).await;
        assert!(status.is_success(), "GET {path}: {status} {body}");
        body
    }

    pub async fn send(&self, method: reqwest::Method, path: &str, body: Value) -> Value {
        let (status, response) = self.call(method.clone(), path, Some(body)).await;
        assert!(status.is_success(), "{method} {path}: {status} {response}");
        response
    }

    pub async fn post(&self, path: &str, body: Value) -> Value {
        self.send(reqwest::Method::POST, path, body).await
    }

    pub async fn healthy(&self) -> bool {
        self.client
            .get(format!("{}/healthz", self.base))
            .send()
            .await
            .is_ok()
    }

    pub async fn events(&self, conversation: &str) -> reqwest::Response {
        let path = format!("/api/conversations/{conversation}/events");
        let response = self
            .client
            .get(format!("{}{path}", self.base))
            .header("authorization", self.authorization("GET", &path, b""))
            .send()
            .await
            .expect("open conversation events");
        assert!(
            response.status().is_success(),
            "events: {}",
            response.status()
        );
        assert_eq!(response.headers()["content-type"], "text/event-stream");
        response
    }

    /// One admitted HTTP turn; returns its persisted display message through updates.
    pub async fn turn(&self, conversation: &str, message: &str) -> Value {
        self.turn_with(conversation, message, json!({})).await
    }

    /// A chat turn whose payload also carries `extra` fields, e.g. `profile_id`.
    pub async fn turn_with(&self, conversation: &str, message: &str, extra: Value) -> Value {
        let before = self
            .get(&format!("/api/conversations/{conversation}/updates"))
            .await;
        let mut payload = json!({"conversationId": conversation, "message": message});
        for (key, value) in extra.as_object().into_iter().flatten() {
            payload[key] = value.clone();
        }
        let run = self.post("/api/runs", payload).await;
        let terminal = self
            .wait_terminal(run["id"].as_str().expect("admitted run id"))
            .await;
        assert_eq!(terminal["state"], "completed", "{terminal}");
        let updates = self
            .get(&format!(
                "/api/conversations/{conversation}/updates?cursor={}",
                before["cursor"].as_str().unwrap()
            ))
            .await;
        updates["upserts"]
            .as_array()
            .expect("delta upserts")
            .iter()
            .map(|entry| &entry["message"])
            .rev()
            .find(|message| message["role"] == "assistant" && message["tool_calls"].is_null())
            .cloned()
            .unwrap_or_else(|| panic!("completed turn has no delivered reply: {updates}"))
    }

    pub async fn wait_terminal(&self, run: &str) -> Value {
        tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                let detail = self.get(&format!("/api/runs/{run}")).await;
                let snapshot = &detail["snapshot"];
                if matches!(
                    snapshot["state"].as_str(),
                    Some("completed" | "failed" | "aborted")
                ) {
                    return snapshot.clone();
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("run reaches a terminal state")
    }
}
