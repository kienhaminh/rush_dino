//! `AxumClientGateway`: Cloud-side bidirectional WSS/RPC gateway for Local Clients.
//!
//! Manages connected devices, validates `Hello`/`HelloAck` handshakes, populates
//! `ConnectedDeviceRegistry`, dynamically registers `RemoteClientTool`s into
//! `ToolRegistry` under `ToolSource::Client(device_id)`, and routes `ToolInvoke` /
//! `ToolCancel` / `ToolResult` messages.

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, RwLock, Weak,
    },
    time::Duration,
};

use async_trait::async_trait;
use axum::extract::ws::{Message, WebSocket};
use futures::{SinkExt, StreamExt};
use rushdino_agent::{
    build_client_tools, ClientGateway, DeviceDescriptor, SharedClientGateway, ToolRegistry,
    ToolSource,
};
use rushdino_client_rpc::{ClientHello, RemoteToolSpec, RpcMessage, PROTOCOL_VERSION};
use rushdino_common::{time::unix_secs, AppError, Result};
use serde_json::Value;
use tokio::sync::{mpsc, oneshot};

const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(25);

struct ConnectedClient {
    conn_id: u64,
    descriptor: DeviceDescriptor,
    tx: mpsc::Sender<String>,
}

struct PendingCall {
    client_id: String,
    tx: oneshot::Sender<Result<Value>>,
}

pub struct AxumClientGateway {
    clients: RwLock<HashMap<String, ConnectedClient>>,
    pending: Mutex<HashMap<String, PendingCall>>,
    registry: RwLock<Option<Weak<ToolRegistry>>>,
    next_conn_id: AtomicU64,
}

impl Default for AxumClientGateway {
    fn default() -> Self {
        Self::new()
    }
}

impl AxumClientGateway {
    pub fn new() -> Self {
        Self {
            clients: RwLock::new(HashMap::new()),
            pending: Mutex::new(HashMap::new()),
            registry: RwLock::new(None),
            next_conn_id: AtomicU64::new(1),
        }
    }

    pub fn connected_devices(&self) -> Vec<DeviceDescriptor> {
        self.clients
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .map(|c| c.descriptor.clone())
            .collect()
    }

    pub fn device_status(&self, device_id: &str) -> Option<DeviceDescriptor> {
        self.clients
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(device_id)
            .map(|c| c.descriptor.clone())
    }

    pub fn attach_registry(self: &Arc<Self>, registry: &Arc<ToolRegistry>) {
        *self.registry.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::downgrade(registry));
        self.register_into(registry);
    }

    pub fn register_into(self: &Arc<Self>, registry: &ToolRegistry) {
        let snapshot: Vec<DeviceDescriptor> = self.connected_devices();
        let gateway: SharedClientGateway = self.clone();
        for descriptor in snapshot {
            let device_id = descriptor.device_id.clone();
            let tools = build_client_tools(&device_id, descriptor.tools.clone(), gateway.clone());
            registry.runtimes().register_device(descriptor);
            registry.replace_client_tools(device_id, tools);
        }
    }

    fn sync_device_connected(self: &Arc<Self>, descriptor: DeviceDescriptor) {
        let maybe_registry = self
            .registry
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .and_then(Weak::upgrade);
        if let Some(registry) = maybe_registry {
            let device_id = descriptor.device_id.clone();
            let gateway: SharedClientGateway = self.clone();
            let tools = build_client_tools(&device_id, descriptor.tools.clone(), gateway);
            registry.runtimes().register_device(descriptor);
            registry.replace_client_tools(device_id, tools);
        }
    }

    fn sync_client_tools(self: &Arc<Self>, device_id: &str, specs: Vec<RemoteToolSpec>) {
        let maybe_registry = self
            .registry
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .and_then(Weak::upgrade);
        if let Some(registry) = maybe_registry {
            let gateway: SharedClientGateway = self.clone();
            let tools = build_client_tools(device_id, specs.clone(), gateway);
            registry.runtimes().update_device_tools(device_id, specs);
            registry.replace_client_tools(device_id.to_owned(), tools);
        }
    }

    fn remove_client_tools(&self, device_id: &str) {
        let maybe_registry = self
            .registry
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .and_then(Weak::upgrade);
        if let Some(registry) = maybe_registry {
            registry.runtimes().unregister_device(device_id);
            registry.replace_source(ToolSource::Client(device_id.to_owned()), Vec::new());
        }
    }

    fn resolve_result(
        &self,
        request_id: String,
        ok: bool,
        output: Option<Value>,
        error: Option<String>,
    ) {
        let pending = self
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&request_id);
        let Some(pending) = pending else {
            return;
        };
        let result = if ok {
            Ok(output.unwrap_or(Value::Null))
        } else {
            Err(AppError::Validation(error.unwrap_or_else(|| {
                "Local client tool execution failed".to_owned()
            })))
        };
        let _ = pending.tx.send(result);
    }

    fn clear_connection(&self, device_id: &str, conn_id: u64) {
        let removed = {
            let mut clients = self.clients.write().unwrap_or_else(|e| e.into_inner());
            if clients.get(device_id).is_some_and(|c| c.conn_id == conn_id) {
                clients.remove(device_id);
                true
            } else {
                false
            }
        };
        if removed {
            self.remove_client_tools(device_id);
            let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            let keys: Vec<String> = pending
                .iter()
                .filter(|(_, call)| call.client_id == device_id)
                .map(|(k, _)| k.clone())
                .collect();
            for key in keys {
                if let Some(call) = pending.remove(&key) {
                    let _ = call.tx.send(Err(AppError::Agent(format!(
                        "Local device `{device_id}` disconnected"
                    ))));
                }
            }
        }
    }

    pub async fn handle_socket(
        self: Arc<Self>,
        mut socket: WebSocket,
        authenticated_device_id: Option<String>,
    ) {
        let hello = match tokio::time::timeout(HANDSHAKE_TIMEOUT, socket.next()).await {
            Ok(Some(Ok(Message::Text(text)))) => match serde_json::from_str::<RpcMessage>(&text) {
                Ok(RpcMessage::Hello(hello)) => hello,
                _ => {
                    let _ =
                        send_ack(&mut socket, false, Some("Expected Hello message".into())).await;
                    return;
                }
            },
            _ => return,
        };

        let ClientHello {
            protocol_version,
            device_id,
            device_name,
            platform,
            arch,
            capabilities,
            tools,
        } = hello;

        if protocol_version != PROTOCOL_VERSION {
            let _ = send_ack(
                &mut socket,
                false,
                Some(format!(
                    "Unsupported protocol version {protocol_version} (expected {PROTOCOL_VERSION})"
                )),
            )
            .await;
            return;
        }

        // If the connection was authenticated via an Ed25519 device key, bind the
        // session to that verified device ID so clients cannot impersonate another device.
        let effective_device_id = authenticated_device_id.unwrap_or(device_id);
        if effective_device_id.trim().is_empty() {
            let _ = send_ack(&mut socket, false, Some("device_id is required".into())).await;
            return;
        }
        if send_ack(&mut socket, true, None).await.is_err() {
            return;
        }

        let descriptor = DeviceDescriptor {
            device_id: effective_device_id.clone(),
            device_name,
            platform,
            arch,
            capabilities,
            tools: tools.clone(),
            connected_at_unix: unix_secs(),
        };

        let conn_id = self.next_conn_id.fetch_add(1, Ordering::Relaxed);
        let (tx, mut rx) = mpsc::channel::<String>(64);
        {
            let mut clients = self.clients.write().unwrap_or_else(|e| e.into_inner());
            clients.insert(
                effective_device_id.clone(),
                ConnectedClient {
                    conn_id,
                    descriptor: descriptor.clone(),
                    tx,
                },
            );
        }
        self.sync_device_connected(descriptor);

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
                        Some(Ok(Message::Text(text))) => {
                            let Ok(msg) = serde_json::from_str::<RpcMessage>(&text) else {
                                continue;
                            };
                            match msg {
                                RpcMessage::ToolResult { request_id, ok, output, error } => {
                                    self.resolve_result(request_id, ok, output, error);
                                }
                                RpcMessage::ToolsUpdated { tools } => {
                                    if let Some(client) = self
                                        .clients
                                        .write()
                                        .unwrap_or_else(|e| e.into_inner())
                                        .get_mut(&effective_device_id)
                                    {
                                        client.descriptor.tools = tools.clone();
                                    }
                                    self.sync_client_tools(&effective_device_id, tools);
                                }
                                RpcMessage::Ping { ts } => {
                                    if let Ok(encoded) = serde_json::to_string(&RpcMessage::Pong { ts }) {
                                        if sink.send(Message::Text(encoded)).await.is_err() {
                                            break;
                                        }
                                    }
                                }
                                _ => {}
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

        self.clear_connection(&effective_device_id, conn_id);
    }
}

async fn send_ack(
    socket: &mut WebSocket,
    accepted: bool,
    error: Option<String>,
) -> std::result::Result<(), ()> {
    let ack = RpcMessage::HelloAck {
        protocol_version: PROTOCOL_VERSION,
        accepted,
        error,
    };
    let text = serde_json::to_string(&ack).map_err(|_| ())?;
    socket.send(Message::Text(text)).await.map_err(|_| ())
}

#[async_trait]
impl ClientGateway for AxumClientGateway {
    fn is_client_connected(&self, client_id: &str) -> bool {
        self.clients
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(client_id)
    }

    fn connected_clients(&self) -> Vec<String> {
        self.clients
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .keys()
            .cloned()
            .collect()
    }

    async fn invoke_tool(
        &self,
        client_id: &str,
        tool_name: &str,
        arguments: Value,
        timeout: Option<Duration>,
    ) -> Result<Value> {
        let tx = {
            let clients = self.clients.read().unwrap_or_else(|e| e.into_inner());
            clients.get(client_id).map(|c| c.tx.clone()).ok_or_else(|| {
                AppError::Agent(format!(
                    "Local device `{client_id}` is not connected. Open the RushDino desktop app to run local tools."
                ))
            })?
        };

        let request_id = uuid::Uuid::new_v4().to_string();
        let timeout_dur = timeout.unwrap_or(DEFAULT_REQUEST_TIMEOUT);
        let msg = RpcMessage::ToolInvoke {
            request_id: request_id.clone(),
            tool_name: tool_name.to_owned(),
            arguments,
            timeout_ms: Some(timeout_dur.as_millis() as u64),
        };
        let text = serde_json::to_string(&msg)
            .map_err(|e| AppError::Agent(format!("Failed to encode ToolInvoke: {e}")))?;

        let (resp_tx, resp_rx) = oneshot::channel();
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(
                request_id.clone(),
                PendingCall {
                    client_id: client_id.to_owned(),
                    tx: resp_tx,
                },
            );

        if tx.send(text).await.is_err() {
            self.pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&request_id);
            return Err(AppError::Agent(format!(
                "Local device `{client_id}` disconnected"
            )));
        }

        match tokio::time::timeout(timeout_dur, resp_rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(AppError::Agent(format!(
                "Local device `{client_id}` disconnected"
            ))),
            Err(_) => {
                self.pending
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&request_id);
                if let Ok(cancel) = serde_json::to_string(&RpcMessage::ToolCancel {
                    request_id,
                    reason: Some("Server request timed out".to_owned()),
                }) {
                    let _ = tx.send(cancel).await;
                }
                Err(AppError::Agent(format!(
                    "Local tool `{tool_name}` on device `{client_id}` timed out"
                )))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{extract::State, routing::get, Router};
    use rushdino_agent::{
        AgentHarness, Tool, ToolCategory, ToolContext, ToolInvocation, ToolMetadata,
    };
    use rushdino_local_client::{
        tools::register_default_tools, ConnectionManager, LocalPolicy, LocalToolExecutor,
        LocalToolRegistry, TaskManager,
    };
    use serde_json::json;

    struct DummyCloudRead;

    #[async_trait]
    impl Tool for DummyCloudRead {
        fn name(&self) -> &str {
            "read"
        }
        fn description(&self) -> &str {
            "cloud read"
        }
        fn parameters(&self) -> Value {
            json!({"type": "object"})
        }
        fn metadata(&self) -> ToolMetadata {
            ToolMetadata::builtin("read", ToolCategory::Files)
        }
        async fn execute_with_context(&self, _: &ToolContext, _: Value) -> Result<String> {
            Ok("from-cloud".into())
        }
    }

    #[tokio::test]
    async fn end_to_end_wss_rpc_registers_invokes_and_cleans_up_local_tools() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let rd_home = home.join(".rushdino");
        std::fs::create_dir_all(&rd_home).unwrap();

        let registry = Arc::new(ToolRegistry::new());
        registry.register(DummyCloudRead);
        let gateway = Arc::new(AxumClientGateway::new());
        gateway.attach_registry(&registry);

        let app = Router::new()
            .route(
                "/ws",
                get(
                    |ws: axum::extract::WebSocketUpgrade,
                     State(gw): State<Arc<AxumClientGateway>>| async move {
                        ws.on_upgrade(move |socket| gw.handle_socket(socket, None))
                    },
                ),
            )
            .with_state(gateway.clone());

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server_task = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let local_registry = Arc::new(LocalToolRegistry::new());
        register_default_tools(&local_registry);
        let policy = Arc::new(LocalPolicy::with_homes(Some(home.clone()), Some(rd_home)));
        let executor = Arc::new(LocalToolExecutor::new(
            local_registry,
            policy,
            Arc::new(TaskManager::new()),
        ));
        let conn = ConnectionManager::new("desktop-test", "Test Desktop", executor);

        let url = format!("ws://{addr}/ws");
        let (ws_stream, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
        let client_task = tokio::spawn(async move {
            let _ = conn.run_session(ws_stream).await;
        });

        // Wait until the handshake registers the device and its canonical tools.
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if gateway.is_client_connected("desktop-test")
                    && registry.get_client("read", Some("desktop-test")).is_some()
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("client handshake timed out");

        let devices = registry.runtimes().devices();
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].runtime_id, "desktop-test");
        assert_eq!(devices[0].name, "Test Desktop");
        assert_eq!(devices[0].tools.len(), 6);
        // Cloud + desktop-test are both in RuntimeRegistry.
        assert_eq!(registry.runtimes().list().len(), 2);

        // AgentHarness::resolve_tool routes relative paths to Cloud, ~/ paths to Client!
        let cloud_inv = ToolInvocation {
            call_id: "1".into(),
            tool_name: "read".into(),
            arguments: json!({"path": "documents/notes.txt"}),
            context: ToolContext::default(),
        };
        let resolved_cloud = AgentHarness::resolve_tool(&registry, &cloud_inv).unwrap();
        assert!(!resolved_cloud.metadata().source.is_client());
        assert_eq!(
            resolved_cloud
                .execute_with_context(&ToolContext::default(), cloud_inv.arguments)
                .await
                .unwrap(),
            "from-cloud"
        );

        let write_tool = registry.get_client("write", Some("desktop-test")).unwrap();
        let write_out = write_tool
            .execute_with_context(
                &ToolContext::default(),
                json!({"path": "~/hello.txt", "content": "hello from rpc\n"}),
            )
            .await
            .unwrap();
        assert!(write_out.contains("Created"));

        let client_inv = ToolInvocation {
            call_id: "2".into(),
            tool_name: "read".into(),
            arguments: json!({"path": "~/hello.txt"}),
            context: ToolContext::default(),
        };
        let resolved_client = AgentHarness::resolve_tool(&registry, &client_inv).unwrap();
        assert!(resolved_client.metadata().source.is_client());
        let read_out = resolved_client
            .execute_with_context(&ToolContext::default(), client_inv.arguments)
            .await
            .unwrap();
        assert!(read_out.contains("hello from rpc"));

        let bash_tool = registry.get_client("bash", Some("desktop-test")).unwrap();
        let bash_out = bash_tool
            .execute_with_context(&ToolContext::default(), json!({"command": "cat hello.txt"}))
            .await
            .unwrap();
        assert!(bash_out.contains("hello from rpc"));

        // Disconnect client and verify DeviceRegistry + ToolRegistry cleanup.
        client_task.abort();
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if !gateway.is_client_connected("desktop-test")
                    && registry.runtimes().devices().is_empty()
                    && registry.get_client("read", Some("desktop-test")).is_none()
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("client disconnect cleanup timed out");

        server_task.abort();
    }
}
