//! HMAC-signed HTTP and WebSocket client for a server bound to a real port.
use std::time::Duration;

use axum::Router;
use futures::{SinkExt, StreamExt};
use rushdino_security::auth_hmac::{canonical_message, compute_hmac};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, Message},
};

pub async fn serve(app: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
    format!("http://{addr}")
}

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

    fn authorization(&self, method: &str, path: &str, body: &[u8]) -> String {
        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock after epoch")
            .as_secs();
        let nonce = uuid::Uuid::new_v4().to_string();
        let signature = compute_hmac(
            self.secret.as_bytes(),
            &canonical_message(timestamp, &nonce, method, path, body),
        );
        format!("HMAC-SHA256 {timestamp}.{nonce}.{signature}")
    }

    pub async fn get(&self, path: &str) -> Value {
        let response = self
            .client
            .get(format!("{}{path}", self.base))
            .header(
                "authorization",
                self.authorization("GET", path.split('?').next().unwrap_or(path), b""),
            )
            .send()
            .await
            .expect("GET");
        assert!(
            response.status().is_success(),
            "GET {path}: {}",
            response.status()
        );
        response.json().await.expect("JSON body")
    }

    pub async fn send(&self, method: reqwest::Method, path: &str, body: Value) -> Value {
        let bytes = serde_json::to_vec(&body).expect("serialize body");
        let response = self
            .client
            .request(method.clone(), format!("{}{path}", self.base))
            .header("content-type", "application/json")
            .header(
                "authorization",
                self.authorization(method.as_str(), path, &bytes),
            )
            .body(bytes)
            .send()
            .await
            .expect("request");
        let status = response.status();
        let body: Value = response.json().await.unwrap_or(Value::Null);
        assert!(status.is_success(), "{method} {path}: {status} {body}");
        body
    }

    /// One chat turn over WebSocket; returns the final assistant message.
    pub async fn turn(&self, conversation: &str, message: &str) -> Value {
        let ws_url = self.base.replacen("http://", "ws://", 1) + "/api/ws/chat";
        let mut request = ws_url.into_client_request().expect("websocket request");
        request.headers_mut().insert(
            "authorization",
            self.authorization("GET", "/api/ws/chat", b"")
                .parse()
                .unwrap(),
        );
        let (mut socket, _) = connect_async(request).await.expect("connect websocket");
        socket
            .send(Message::Text(
                json!({"conversation_id": conversation, "message": message}).to_string(),
            ))
            .await
            .expect("send chat");
        let reply = tokio::time::timeout(Duration::from_secs(20), async {
            while let Some(Ok(frame)) = socket.next().await {
                let Message::Text(text) = frame else { continue };
                let payload: Value = serde_json::from_str(&text).unwrap_or_default();
                match payload["type"].as_str() {
                    Some("assistant_message") if payload.get("plan_id").is_none() => {
                        return payload
                    }
                    Some("error") => panic!("chat failed: {payload}"),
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

    pub async fn wait_for_plan(&self, plan: &str, state: &str) -> Value {
        for _ in 0..200 {
            let detail = self.get(&format!("/api/plans/{plan}")).await;
            if detail["state"] == state {
                return detail;
            }
            assert!(
                !matches!(
                    detail["state"].as_str(),
                    Some("failed" | "cancelled" | "unknown")
                ),
                "plan ended early: {detail}"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("plan {plan} never reached {state}");
    }
}
