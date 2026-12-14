use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use axum::extract::ws::{Message, WebSocket};
use futures::{SinkExt, StreamExt};
use rushdino_agent::ClientFsOp;
use rushdino_common::{AppError, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::{mpsc, oneshot};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(25);

struct ActiveClient {
    id: u64,
    tx: mpsc::Sender<String>,
}

#[derive(Deserialize)]
struct ClientFsResponse {
    id: String,
    ok: bool,
    output: Option<Value>,
    error: Option<String>,
}

pub struct ClientFsBridge {
    active: Mutex<Option<ActiveClient>>,
    pending: Mutex<HashMap<String, oneshot::Sender<Result<Value>>>>,
    next_conn_id: AtomicU64,
}

impl Default for ClientFsBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl ClientFsBridge {
    pub fn new() -> Self {
        Self {
            active: Mutex::new(None),
            pending: Mutex::new(HashMap::new()),
            next_conn_id: AtomicU64::new(1),
        }
    }

    pub fn is_connected(&self) -> bool {
        self.active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
    }

    pub async fn call(&self, op: ClientFsOp) -> Result<Value> {
        let tx = {
            let guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
            guard.as_ref().map(|c| c.tx.clone()).ok_or_else(|| {
                AppError::Agent(
                    "No desktop client is connected to serve local files. Open the RushDino desktop app to access local paths."
                        .to_owned(),
                )
            })?
        };

        let id = uuid::Uuid::new_v4().to_string();
        let mut payload = serde_json::to_value(&op)
            .map_err(|e| AppError::Agent(format!("Failed to encode client FS request: {e}")))?;
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("id".to_owned(), json!(id));
        }
        let text = serde_json::to_string(&payload)
            .map_err(|e| AppError::Agent(format!("Failed to serialize client FS request: {e}")))?;

        let (resp_tx, resp_rx) = oneshot::channel();
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id.clone(), resp_tx);

        if tx.send(text).await.is_err() {
            self.pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&id);
            return Err(AppError::Agent("Desktop client disconnected".to_owned()));
        }

        match tokio::time::timeout(REQUEST_TIMEOUT, resp_rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(AppError::Agent("Desktop client disconnected".to_owned())),
            Err(_) => {
                self.pending
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&id);
                Err(AppError::Agent(
                    "Desktop client file request timed out".to_owned(),
                ))
            }
        }
    }

    fn resolve_response(&self, text: &str) {
        let Ok(resp) = serde_json::from_str::<ClientFsResponse>(text) else {
            return;
        };
        let tx = self
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&resp.id);
        let Some(tx) = tx else {
            return;
        };
        let result = if resp.ok {
            Ok(resp.output.unwrap_or(Value::Null))
        } else {
            Err(AppError::Validation(resp.error.unwrap_or_else(|| {
                "Desktop file operation failed".to_owned()
            })))
        };
        let _ = tx.send(result);
    }

    fn clear_connection(&self, conn_id: u64) {
        let removed_active = {
            let mut active = self.active.lock().unwrap_or_else(|e| e.into_inner());
            if active.as_ref().is_some_and(|c| c.id == conn_id) {
                *active = None;
                true
            } else {
                false
            }
        };
        if removed_active {
            let drained: Vec<_> = self
                .pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .drain()
                .map(|(_, tx)| tx)
                .collect();
            for tx in drained {
                let _ = tx.send(Err(AppError::Agent(
                    "Desktop client disconnected".to_owned(),
                )));
            }
        }
    }

    pub async fn handle_socket(self: Arc<Self>, socket: WebSocket) {
        let conn_id = self.next_conn_id.fetch_add(1, Ordering::Relaxed);
        let (tx, mut rx) = mpsc::channel::<String>(64);
        {
            let mut active = self.active.lock().unwrap_or_else(|e| e.into_inner());
            *active = Some(ActiveClient { id: conn_id, tx });
        }

        let (mut sink, mut source) = socket.split();
        let mut keepalive = tokio::time::interval(KEEPALIVE_INTERVAL);
        keepalive.tick().await;

        loop {
            tokio::select! {
                outgoing = rx.recv() => {
                    let Some(text) = outgoing else { break };
                    if sink.send(Message::Text(text)).await.is_err() {
                        break;
                    }
                }
                _ = keepalive.tick() => {
                    if sink.send(Message::Ping(Vec::new())).await.is_err() {
                        break;
                    }
                }
                incoming = source.next() => {
                    match incoming {
                        Some(Ok(Message::Text(text))) => self.resolve_response(&text),
                        Some(Ok(Message::Ping(payload))) => {
                            if sink.send(Message::Pong(payload)).await.is_err() {
                                break;
                            }
                        }
                        Some(Ok(Message::Pong(_))) => {}
                        Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                        Some(Ok(_)) => {}
                    }
                }
            }
        }

        self.clear_connection(conn_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn disconnected_bridge_fails_calls_immediately() {
        let bridge = ClientFsBridge::new();
        assert!(!bridge.is_connected());
        let err = bridge
            .call(ClientFsOp::Read {
                path: "/tmp/a.txt".into(),
                offset: 0,
                limit: 10,
            })
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("No desktop client is connected"), "{err}");
    }

    #[tokio::test]
    async fn correlates_responses_errors_and_clears_pending_on_disconnect() {
        let bridge = Arc::new(ClientFsBridge::new());
        let (tx, mut rx) = mpsc::channel::<String>(8);
        {
            let mut active = bridge.active.lock().unwrap();
            *active = Some(ActiveClient { id: 1, tx });
        }
        assert!(bridge.is_connected());

        let b1 = bridge.clone();
        let ok_call = tokio::spawn(async move {
            b1.call(ClientFsOp::Read {
                path: "~/foo.txt".into(),
                offset: 0,
                limit: 5,
            })
            .await
        });

        let req_text = rx.recv().await.unwrap();
        let req_json: Value = serde_json::from_str(&req_text).unwrap();
        let req_id = req_json["id"].as_str().unwrap().to_owned();
        assert_eq!(req_json["op"], "read");
        bridge.resolve_response(
            &json!({"id": req_id, "ok": true, "output": "1\thello\n"}).to_string(),
        );
        assert_eq!(ok_call.await.unwrap().unwrap(), json!("1\thello\n"));

        let b2 = bridge.clone();
        let err_call = tokio::spawn(async move {
            b2.call(ClientFsOp::Write {
                path: "/etc/shadow".into(),
                content: "x".into(),
                expected_revision: Some("rev".into()),
            })
            .await
        });
        let req_text = rx.recv().await.unwrap();
        let req_json: Value = serde_json::from_str(&req_text).unwrap();
        let req_id = req_json["id"].as_str().unwrap().to_owned();
        assert_eq!(req_json["op"], "checked_write");
        assert_eq!(req_json["expected_revision"], "rev");
        bridge.resolve_response(
            &json!({"id": req_id, "ok": false, "error": "Access denied"}).to_string(),
        );
        let err = err_call.await.unwrap().unwrap_err().to_string();
        assert!(err.contains("Access denied"), "{err}");

        let b3 = bridge.clone();
        let pending_call = tokio::spawn(async move {
            b3.call(ClientFsOp::Glob {
                pattern: "*.rs".into(),
                path: "~/project".into(),
                limit: 10,
            })
            .await
        });
        let _ = rx.recv().await.unwrap();
        bridge.clear_connection(1);
        assert!(!bridge.is_connected());
        let disc_err = pending_call.await.unwrap().unwrap_err().to_string();
        assert!(disc_err.contains("disconnected"), "{disc_err}");
    }
}
