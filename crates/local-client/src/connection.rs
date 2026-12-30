//! `ConnectionManager`: maintains a bidirectional WSS/RPC connection to the server's
//! `ClientGateway`, performs the `Hello`/`HelloAck` handshake, and dispatches incoming
//! `ToolInvoke` / `ToolCancel` messages to `LocalToolExecutor`.

use std::{sync::Arc, time::Duration};

use futures::{Sink, SinkExt, Stream, StreamExt};
use rushdino_client_rpc::{ClientHello, RpcMessage, PROTOCOL_VERSION};
use tokio::sync::{mpsc, Semaphore};
use tokio_tungstenite::tungstenite::{Error as WsError, Message};

use crate::executor::LocalToolExecutor;

const MAX_CONCURRENT_SKILL_READS: usize = 4;

pub struct ConnectionManager {
    device_id: String,
    device_name: String,
    executor: Arc<LocalToolExecutor>,
    skill_read_permits: Arc<Semaphore>,
}

impl ConnectionManager {
    pub fn new(
        device_id: impl Into<String>,
        device_name: impl Into<String>,
        executor: Arc<LocalToolExecutor>,
    ) -> Self {
        Self {
            device_id: device_id.into(),
            device_name: device_name.into(),
            executor,
            skill_read_permits: Arc::new(Semaphore::new(MAX_CONCURRENT_SKILL_READS)),
        }
    }

    /// Runs a single connected WebSocket session until close or error.
    pub async fn run_session<S>(&self, ws_stream: S) -> Result<(), String>
    where
        S: Stream<Item = Result<Message, WsError>>
            + Sink<Message, Error = WsError>
            + Unpin
            + Send
            + 'static,
    {
        let (mut sink, mut source) = ws_stream.split();

        let tools = self.executor.specs();
        let mut capabilities = vec!["fs".into(), "shell".into(), "vision".into()];
        if tools
            .iter()
            .any(|tool| tool.name == rushdino_client_rpc::computer_use::NAME)
        {
            capabilities.push(rushdino_client_rpc::computer_use::NAME.into());
        }
        let hello = RpcMessage::Hello(ClientHello {
            protocol_version: PROTOCOL_VERSION,
            device_id: self.device_id.clone(),
            device_name: self.device_name.clone(),
            platform: std::env::consts::OS.to_owned(),
            arch: std::env::consts::ARCH.to_owned(),
            capabilities,
            tools,
            skills: self.executor.skills(),
        });
        let hello_text =
            serde_json::to_string(&hello).map_err(|e| format!("Failed to serialize Hello: {e}"))?;
        sink.send(Message::Text(hello_text))
            .await
            .map_err(|e| format!("Failed to send Hello: {e}"))?;

        let ack_msg = tokio::time::timeout(Duration::from_secs(15), source.next())
            .await
            .map_err(|_| "Timed out waiting for HelloAck".to_owned())?
            .ok_or_else(|| "Connection closed before HelloAck".to_owned())?
            .map_err(|e| format!("WebSocket error during handshake: {e}"))?;

        match ack_msg {
            Message::Text(text) => {
                let parsed: RpcMessage = serde_json::from_str(&text)
                    .map_err(|e| format!("Invalid HelloAck payload: {e}"))?;
                match parsed {
                    RpcMessage::HelloAck { accepted: true, .. } => {}
                    RpcMessage::HelloAck {
                        accepted: false,
                        error,
                        ..
                    } => {
                        return Err(error.unwrap_or_else(|| "Handshake rejected".to_owned()));
                    }
                    other => {
                        return Err(format!("Expected HelloAck, got {other:?}"));
                    }
                }
            }
            _ => return Err("Expected text HelloAck frame".to_owned()),
        }

        let (resp_tx, mut resp_rx) = mpsc::channel::<String>(64);

        loop {
            tokio::select! {
                outgoing = resp_rx.recv() => {
                    let Some(text) = outgoing else { break };
                    if sink.send(Message::Text(text)).await.is_err() {
                        break;
                    }
                }
                incoming = source.next() => {
                    match incoming {
                        Some(Ok(Message::Text(text))) => {
                            if let Some(reply) = self.handle_incoming(&text, &resp_tx) {
                                if sink.send(reply).await.is_err() { break; }
                            }
                        }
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

        self.executor.cancel_all();
        Ok(())
    }

    fn handle_incoming(&self, text: &str, resp_tx: &mpsc::Sender<String>) -> Option<Message> {
        let Ok(msg) = serde_json::from_str::<RpcMessage>(text) else {
            tracing::warn!("ignoring malformed RPC message from server");
            return None;
        };

        match msg {
            RpcMessage::ToolInvoke {
                request_id,
                tool_name,
                arguments,
                timeout_ms,
            } => {
                let executor = self.executor.clone();
                let tx = resp_tx.clone();
                let registration = executor.track(request_id);
                tokio::spawn(async move {
                    let reply = executor
                        .invoke_registered(registration, &tool_name, arguments, timeout_ms)
                        .await;
                    if let Ok(encoded) = serde_json::to_string(&reply) {
                        let _ = tx.send(encoded).await;
                    }
                });
            }
            RpcMessage::ToolCancel { request_id, .. } => {
                self.executor.cancel(&request_id);
            }
            RpcMessage::SkillRead { request_id, name } => {
                let Ok(permit) = self.skill_read_permits.clone().try_acquire_owned() else {
                    let reply = RpcMessage::SkillReadResult {
                        request_id,
                        ok: false,
                        content: None,
                        path: None,
                        error: Some("Too many concurrent skill reads".to_owned()),
                    };
                    if let Ok(encoded) = serde_json::to_string(&reply) {
                        let _ = resp_tx.try_send(encoded);
                    }
                    return None;
                };
                let executor = self.executor.clone();
                let tx = resp_tx.clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    let result =
                        tokio::task::spawn_blocking(move || executor.read_skill(&name)).await;
                    let reply = match result {
                        Ok(Ok((content, path))) => RpcMessage::SkillReadResult {
                            request_id,
                            ok: true,
                            content: Some(content),
                            path: Some(path),
                            error: None,
                        },
                        Ok(Err(error)) => RpcMessage::SkillReadResult {
                            request_id,
                            ok: false,
                            content: None,
                            path: None,
                            error: Some(error),
                        },
                        Err(e) => RpcMessage::SkillReadResult {
                            request_id,
                            ok: false,
                            content: None,
                            path: None,
                            error: Some(format!("Skill worker failed: {e}")),
                        },
                    };
                    if let Ok(encoded) = serde_json::to_string(&reply) {
                        let _ = tx.send(encoded).await;
                    }
                });
            }
            RpcMessage::Hello(_)
            | RpcMessage::HelloAck { .. }
            | RpcMessage::ToolResult { .. }
            | RpcMessage::SkillReadResult { .. } => {}
        }
        None
    }

    /// Connects in a resilient reconnect loop with exponential backoff (2s -> 10s).
    pub async fn run_forever<F, Fut, S>(self: Arc<Self>, mut connect: F)
    where
        F: FnMut() -> Fut + Send,
        Fut: std::future::Future<Output = Result<S, String>> + Send,
        S: Stream<Item = Result<Message, WsError>>
            + Sink<Message, Error = WsError>
            + Unpin
            + Send
            + 'static,
    {
        let mut backoff = Duration::from_secs(2);
        loop {
            match connect().await {
                Ok(ws) => {
                    backoff = Duration::from_secs(2);
                    if let Err(err) = self.run_session(ws).await {
                        tracing::debug!("local-client session ended: {err}");
                    }
                }
                Err(err) => {
                    tracing::debug!("local-client connect failed: {err}");
                }
            }
            tokio::time::sleep(backoff).await;
            backoff = (backoff * 2).min(Duration::from_secs(10));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        policy::LocalPolicy,
        registry::{LocalTool, LocalToolContext, LocalToolRegistry},
        task_manager::TaskManager,
    };
    use rushdino_client_rpc::RemoteToolSpec;
    use serde_json::Value;
    use std::sync::atomic::{AtomicBool, Ordering};

    struct Probe(Arc<AtomicBool>);
    #[async_trait::async_trait]
    impl LocalTool for Probe {
        fn spec(&self) -> RemoteToolSpec {
            RemoteToolSpec {
                name: "probe".into(),
                description: String::new(),
                parameters: Value::Null,
                category: None,
                concurrency_safe: true,
                timeout_secs: None,
            }
        }
        async fn execute(&self, _: &LocalToolContext, _: Value) -> Result<Value, String> {
            self.0.store(true, Ordering::SeqCst);
            Ok(Value::Null)
        }
    }

    fn fixture() -> (ConnectionManager, Arc<TaskManager>, Arc<AtomicBool>) {
        let ran = Arc::new(AtomicBool::new(false));
        let registry = Arc::new(LocalToolRegistry::new());
        registry.register(Probe(ran.clone()));
        let tasks = Arc::new(TaskManager::new());
        let executor = LocalToolExecutor::new(
            registry,
            Arc::new(LocalPolicy::with_homes(None, None)),
            tasks.clone(),
        );
        (
            ConnectionManager::new("test", "test", Arc::new(executor)),
            tasks,
            ran,
        )
    }

    #[tokio::test(flavor = "current_thread")]
    async fn cancel_and_disconnect_before_worker_poll() {
        for disconnect in [false, true] {
            let (manager, tasks, ran) = fixture();
            let (tx, mut rx) = mpsc::channel(1);
            let invoke = RpcMessage::ToolInvoke {
                request_id: "r".into(),
                tool_name: "probe".into(),
                arguments: Value::Null,
                timeout_ms: disconnect.then_some(1000),
            };
            manager.handle_incoming(&serde_json::to_string(&invoke).unwrap(), &tx);
            assert_eq!(tasks.active_count(), 1);
            if disconnect {
                manager.executor.cancel_all();
            } else {
                let cancel = RpcMessage::ToolCancel {
                    request_id: "r".into(),
                    reason: None,
                };
                manager.handle_incoming(&serde_json::to_string(&cancel).unwrap(), &tx);
            }
            drop(tx);
            let reply = serde_json::from_str::<RpcMessage>(&rx.recv().await.unwrap()).unwrap();
            assert!(
                matches!(reply, RpcMessage::ToolResult { ok:false,error: Some(e), .. } if e.contains("cancelled"))
            );
            assert!(!ran.load(Ordering::SeqCst));
            assert_eq!(tasks.active_count(), 0);
        }
    }
}
