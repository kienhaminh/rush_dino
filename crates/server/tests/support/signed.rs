//! HMAC-signed HTTP and WebSocket client for a server bound to a real port.
use std::time::Duration;

use axum::Router;
use futures::{SinkExt, StreamExt};
use rushdino_security::auth_hmac::{canonical_message, compute_hmac};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::{sync::oneshot, task::JoinHandle};
use tokio_tungstenite::tungstenite::Message;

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

    /// Sends a signed request with a raw text body.
    pub async fn call_text(
        &self,
        method: reqwest::Method,
        path: &str,
        text: &str,
    ) -> (reqwest::StatusCode, Value) {
        let url = format!("{}{path}", self.base);
        let response = self
            .client
            .request(method.clone(), &url)
            .header(
                "authorization",
                self.authorization(method.as_str(), &path_of(&url), text.as_bytes()),
            )
            .header("content-type", "text/plain; charset=utf-8")
            .body(text.to_owned())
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

    /// One chat turn over WebSocket; returns the final assistant message.
    pub async fn turn(&self, conversation: &str, message: &str) -> Value {
        self.turn_with(conversation, message, json!({})).await
    }

    /// A chat turn whose payload also carries `extra` fields, e.g. `profile_id`.
    pub async fn turn_with(&self, conversation: &str, message: &str, extra: Value) -> Value {
        let mut socket = connect_chat(&self.base, &self.secret).await;
        let mut payload = json!({"conversation_id": conversation, "message": message});
        for (key, value) in extra.as_object().into_iter().flatten() {
            payload[key] = value.clone();
        }
        socket
            .send(Message::Text(payload.to_string()))
            .await
            .expect("send chat");
        let reply = tokio::time::timeout(Duration::from_secs(20), async {
            let mut accepted_run = None;
            while let Some(Ok(frame)) = socket.next().await {
                let Message::Text(text) = frame else { continue };
                let payload: Value = serde_json::from_str(&text).unwrap_or_default();
                match payload["type"].as_str() {
                    Some("run_accepted") => {
                        accepted_run = payload["run_id"].as_str().map(str::to_owned);
                    }
                    Some("assistant_message")
                        if payload.get("workflow_id").is_none()
                            && accepted_run
                                .as_deref()
                                .is_some_and(|run| payload["run_id"] == run) =>
                    {
                        return payload;
                    }
                    Some("error") => {
                        panic!("chat failed while awaiting run {accepted_run:?}: {payload}")
                    }
                    _ => {}
                }
            }
            panic!("socket closed before the reply");
        })
        .await
        .expect("reply within timeout");
        let _ = socket.close(None).await;
        reply
    }

    pub async fn wait_for_workflow(&self, workflow: &str, state: &str) -> Value {
        for _ in 0..200 {
            let detail = self.get(&format!("/api/workflows/{workflow}")).await;
            if detail["state"] == state {
                return detail;
            }
            assert!(
                !matches!(
                    detail["state"].as_str(),
                    Some("failed" | "cancelled" | "unknown")
                ),
                "workflow ended early: {detail}"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("workflow {workflow} never reached {state}");
    }
}

/// Opens a signed chat WebSocket, waiting out the server's one-socket-a-second limit.
pub async fn connect_chat(
    base: &str,
    secret: &str,
) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>> {
    use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Error};
    let url = base.replacen("http://", "ws://", 1) + "/api/ws/chat";
    for _ in 0..6 {
        let mut request = url
            .clone()
            .into_client_request()
            .expect("websocket request");
        request.headers_mut().insert(
            "authorization",
            authorization(secret, "GET", "/api/ws/chat", b"")
                .parse()
                .unwrap(),
        );
        match tokio_tungstenite::connect_async(request).await {
            Ok((socket, _)) => return socket,
            Err(Error::Http(response)) if response.status() == 429 => {
                tokio::time::sleep(std::time::Duration::from_millis(1_100)).await;
            }
            Err(error) => panic!("connect websocket: {error:?}"),
        }
    }
    panic!("the chat WebSocket stayed rate limited");
}
