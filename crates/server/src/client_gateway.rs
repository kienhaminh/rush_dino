//! `AxumClientGateway`: Cloud-side bidirectional WSS/RPC gateway for Local Clients.
//!
//! Manages connected devices, validates `Hello`/`HelloAck` handshakes, populates
//! `RuntimeRegistry`, dynamically registers `RemoteClientTool`s into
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
    build_client_tools, ClientGateway, DeviceDescriptor, RemoteSkillContent, ToolRegistry,
};
use rushdino_client_rpc::{ClientHello, RpcMessage, PROTOCOL_VERSION};
use rushdino_common::{time::unix_secs, AppError, Result};
use serde_json::Value;
use tokio::sync::{mpsc, oneshot};

const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
const SKILL_READ_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_REMOTE_SKILL_BYTES: usize = 128 * 1024;
const MAX_ADVERTISED_SKILLS: usize = 256;
const MAX_SKILL_DESCRIPTION_CHARS: usize = 1024;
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

struct PendingSkillCall {
    client_id: String,
    tx: oneshot::Sender<Result<Option<RemoteSkillContent>>>,
}

pub struct AxumClientGateway {
    clients: RwLock<HashMap<String, ConnectedClient>>,
    pending: Mutex<HashMap<String, PendingCall>>,
    pending_skills: Mutex<HashMap<String, PendingSkillCall>>,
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
            pending_skills: Mutex::new(HashMap::new()),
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
        registry.runtimes().set_client_gateway(self.clone());
        self.register_into(registry);
    }

    pub fn register_into(self: &Arc<Self>, registry: &ToolRegistry) {
        for descriptor in self.connected_devices() {
            self.register_device(registry, descriptor);
        }
    }

    fn registry(&self) -> Option<Arc<ToolRegistry>> {
        self.registry
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .and_then(Weak::upgrade)
    }

    fn register_device(self: &Arc<Self>, registry: &ToolRegistry, descriptor: DeviceDescriptor) {
        let mut descriptor = descriptor;
        descriptor.tools.retain(|t| {
            !matches!(
                t.name.as_str(),
                "edit" | "write" | "glob" | "grep" | "preview_html"
            )
        });
        let device_id = descriptor.device_id.clone();
        let tools = build_client_tools(&device_id, descriptor.tools.clone(), self.clone());
        registry.runtimes().register_device(descriptor);
        registry.replace_client_tools(device_id, tools);
    }

    fn remove_client_tools(&self, device_id: &str) {
        if let Some(registry) = self.registry() {
            registry.runtimes().unregister_device(device_id);
            registry.remove_client(device_id);
        }
    }

    fn resolve_result(
        &self,
        device_id: &str,
        request_id: String,
        ok: bool,
        output: Option<Value>,
        error: Option<String>,
    ) {
        let pending = {
            let mut map = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            if map
                .get(&request_id)
                .is_some_and(|call| call.client_id == device_id)
            {
                map.remove(&request_id)
            } else {
                tracing::debug!(
                    device_id = %device_id,
                    request_id = %request_id,
                    "ignoring unknown or mismatched ToolResult"
                );
                None
            }
        };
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

    fn resolve_skill_result(
        &self,
        device_id: &str,
        request_id: String,
        ok: bool,
        content: Option<String>,
        path: Option<String>,
        error: Option<String>,
    ) {
        let pending = {
            let mut map = self
                .pending_skills
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if map
                .get(&request_id)
                .is_some_and(|call| call.client_id == device_id)
            {
                map.remove(&request_id)
            } else {
                tracing::debug!(
                    device_id = %device_id,
                    request_id = %request_id,
                    "ignoring unknown or mismatched SkillReadResult"
                );
                None
            }
        };
        let Some(pending) = pending else {
            return;
        };
        let result = if ok {
            if content
                .as_ref()
                .is_some_and(|body| body.len() > MAX_REMOTE_SKILL_BYTES)
            {
                Err(AppError::Validation(
                    "Local client skill exceeds the 128 KiB size limit".to_owned(),
                ))
            } else {
                Ok(content
                    .zip(path)
                    .map(|(content, path)| RemoteSkillContent { content, path }))
            }
        } else {
            Err(AppError::Validation(error.unwrap_or_else(|| {
                "Local client skill read failed".to_owned()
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
            drop(pending);
            let mut pending_skills = self
                .pending_skills
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let skill_keys: Vec<String> = pending_skills
                .iter()
                .filter(|(_, call)| call.client_id == device_id)
                .map(|(k, _)| k.clone())
                .collect();
            for key in skill_keys {
                if let Some(call) = pending_skills.remove(&key) {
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
            skills,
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

        let skills = sanitize_advertised_skills(skills);
        let descriptor = DeviceDescriptor {
            device_id: effective_device_id.clone(),
            device_name,
            platform,
            arch,
            capabilities,
            tools,
            skills,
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
        if let Some(registry) = self.registry() {
            self.register_device(&registry, descriptor);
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
                        Some(Ok(Message::Text(text))) => {
                            let Ok(msg) = serde_json::from_str::<RpcMessage>(&text) else {
                                continue;
                            };
                            match msg {
                                RpcMessage::ToolResult {
                                    request_id,
                                    ok,
                                    output,
                                    error,
                                } => {
                                    self.resolve_result(
                                        &effective_device_id,
                                        request_id,
                                        ok,
                                        output,
                                        error,
                                    );
                                }
                                RpcMessage::SkillReadResult {
                                    request_id,
                                    ok,
                                    content,
                                    path,
                                    error,
                                } => {
                                    self.resolve_skill_result(
                                        &effective_device_id,
                                        request_id,
                                        ok,
                                        content,
                                        path,
                                        error,
                                    );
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

fn sanitize_advertised_skills(
    skills: Vec<rushdino_client_rpc::RemoteSkillSummary>,
) -> Vec<rushdino_client_rpc::RemoteSkillSummary> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for skill in skills {
        if out.len() >= MAX_ADVERTISED_SKILLS {
            break;
        }
        if rushdino_common::skill_format::validate_name(&skill.name).is_err() {
            continue;
        }
        let desc = skill.description.trim();
        if desc.is_empty() || desc.chars().count() > MAX_SKILL_DESCRIPTION_CHARS {
            continue;
        }
        if !seen.insert(skill.name.clone()) {
            continue;
        }
        out.push(rushdino_client_rpc::RemoteSkillSummary {
            name: skill.name,
            description: desc.to_owned(),
        });
    }
    out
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

    async fn read_skill(&self, client_id: &str, name: &str) -> Result<Option<RemoteSkillContent>> {
        let tx = {
            let clients = self.clients.read().unwrap_or_else(|e| e.into_inner());
            clients
                .get(client_id)
                .map(|c| c.tx.clone())
                .ok_or_else(|| {
                    AppError::Agent(format!("Local device `{client_id}` is not connected."))
                })?
        };
        let request_id = uuid::Uuid::new_v4().to_string();
        let text = serde_json::to_string(&RpcMessage::SkillRead {
            request_id: request_id.clone(),
            name: name.to_owned(),
        })
        .map_err(|e| AppError::Agent(format!("Failed to encode SkillRead: {e}")))?;

        let (resp_tx, resp_rx) = oneshot::channel();
        self.pending_skills
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(
                request_id.clone(),
                PendingSkillCall {
                    client_id: client_id.to_owned(),
                    tx: resp_tx,
                },
            );
        if tx.send(text).await.is_err() {
            self.pending_skills
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&request_id);
            return Err(AppError::Agent(format!(
                "Local device `{client_id}` disconnected"
            )));
        }
        match tokio::time::timeout(SKILL_READ_TIMEOUT, resp_rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(AppError::Agent(format!(
                "Local device `{client_id}` disconnected"
            ))),
            Err(_) => {
                self.pending_skills
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&request_id);
                Err(AppError::Agent(format!(
                    "Reading skill `{name}` on device `{client_id}` timed out"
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
        harness::ExecutionRouter, Tool, ToolCategory, ToolContext, ToolInvocation, ToolMetadata,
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

    struct Loopback {
        registry: Arc<ToolRegistry>,
        gateway: Arc<AxumClientGateway>,
        client_task: tokio::task::JoinHandle<()>,
        server_task: tokio::task::JoinHandle<()>,
    }

    async fn connect_loopback(
        home: &std::path::Path,
        control: rushdino_local_client::tools::computer_use::ComputerUseTool,
    ) -> Loopback {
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
        local_registry.register(control);
        let policy = Arc::new(LocalPolicy::with_homes(
            Some(home.to_owned()),
            Some(home.join(".rushdino")),
        ));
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
                if gateway.device_status("desktop-test").is_some()
                    && registry.get_client("read", Some("desktop-test")).is_some()
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("client handshake timed out");

        Loopback {
            registry,
            gateway,
            client_task,
            server_task,
        }
    }

    #[tokio::test]
    async fn end_to_end_wss_rpc_registers_invokes_and_cleans_up_local_tools() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let rd_home = home.join(".rushdino");
        let skill_dir = rd_home.join("skills").join("device-skill");
        std::fs::create_dir_all(&skill_dir).unwrap();
        std::fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: device-skill\ndescription: Local device procedure\n---\n\nFollow steps.\n",
        )
        .unwrap();

        // Exercise the complete RPC path without sending input to the test machine.
        let Loopback {
            registry,
            gateway,
            client_task,
            server_task,
        } = connect_loopback(
            &home,
            rushdino_local_client::tools::computer_use::ComputerUseTool(|session, _, action, _| {
                assert_eq!(session, "test-control-run");
                assert!(matches!(
                    action,
                    rushdino_client_rpc::computer_use::Action::CursorPosition {}
                ));
                Ok(json!({"x":31,"y":41}))
            }),
        )
        .await;

        let devices = registry.runtimes().devices();
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].runtime_id, "desktop-test");
        assert_eq!(devices[0].name, "Test Desktop");
        assert_eq!(devices[0].tools.len(), 4);
        assert!(devices[0].tools.iter().any(|t| t.name == "view_image"));
        assert_eq!(devices[0].skills.len(), 1);
        assert_eq!(devices[0].skills[0].name, "device-skill");
        let fetched_skill = gateway
            .read_skill("desktop-test", "device-skill")
            .await
            .unwrap()
            .expect("device skill should be readable over WSS/RPC");
        assert!(fetched_skill.content.contains("Follow steps."));
        assert!(fetched_skill.path.ends_with("device-skill/SKILL.md"));
        // Cloud + desktop-test are both in RuntimeRegistry.
        assert_eq!(registry.runtimes().list().len(), 2);

        // ExecutionRouter::resolve routes relative paths to Cloud, ~/ paths to Client!
        let cloud_inv = ToolInvocation {
            call_id: "1".into(),
            tool_name: "read".into(),
            arguments: json!({"path": "documents/notes.txt"}),
            context: ToolContext::default(),
        };
        let resolved_cloud = ExecutionRouter::resolve(&registry, &cloud_inv)
            .unwrap()
            .tool;
        assert!(!resolved_cloud.metadata().source.is_client());
        assert_eq!(
            resolved_cloud
                .execute_with_context(&ToolContext::default(), cloud_inv.arguments)
                .await
                .unwrap(),
            "from-cloud"
        );

        for name in ["write", "edit", "glob", "grep"] {
            assert!(registry.get_client(name, Some("desktop-test")).is_none());
        }
        std::fs::write(home.join("hello.txt"), "hello from rpc\n").unwrap();

        let client_inv = ToolInvocation {
            call_id: "2".into(),
            tool_name: "read".into(),
            arguments: json!({"path": "~/hello.txt"}),
            context: ToolContext::default(),
        };
        let resolved_client = ExecutionRouter::resolve(&registry, &client_inv)
            .unwrap()
            .tool;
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

        // view_image over WSS/RPC attaches pixels to ctx.tool_image and strips the wire payload.
        let sample_png = home.join("sample.png");
        image::RgbImage::from_pixel(32, 16, image::Rgb([20, 120, 220]))
            .save(&sample_png)
            .unwrap();
        let vision_ctx = ToolContext {
            turn_provider: Some(Arc::new(rushdino_providers::Provider::Anthropic(
                rushdino_providers::AnthropicProvider::new(
                    "test".into(),
                    rushdino_providers::types::AnthropicAuth::ApiKey {
                        api_key: "mock".into(),
                    },
                ),
            ))),
            tool_image: Some(Arc::default()),
            ..Default::default()
        };
        let view_inv = ToolInvocation {
            call_id: "3".into(),
            tool_name: "view_image".into(),
            arguments: json!({"path": "~/sample.png"}),
            context: vision_ctx.clone(),
        };
        let resolved_view = ExecutionRouter::resolve(&registry, &view_inv).unwrap().tool;
        assert!(resolved_view.metadata().source.is_client());
        let view_out = resolved_view
            .execute_with_context(&vision_ctx, view_inv.arguments)
            .await
            .unwrap();
        assert!(
            !view_out.contains(rushdino_client_rpc::TOOL_IMAGE_FIELD),
            "{view_out}"
        );
        let view_meta: Value = serde_json::from_str(&view_out).unwrap();
        assert_eq!(view_meta["attached"], true);
        assert_eq!(view_meta["width"], 32);
        assert_eq!(view_meta["height"], 16);
        let attached = vision_ctx.tool_image.as_ref().unwrap().get().unwrap();
        assert_eq!(attached.width, 32);
        assert_eq!(attached.height, 16);
        assert_eq!(attached.mime_type, "image/png");
        let loaded = image::load_from_memory(&attached.data).unwrap().to_rgb8();
        assert_eq!(loaded.get_pixel(5, 5).0, [20, 120, 220]);

        let control = ToolInvocation {
            call_id: "4".into(),
            tool_name: "computer_use".into(),
            arguments: json!({"action":"cursor_position"}),
            context: ToolContext {
                desktop_turn: true,
                run_id: Some("test-control-run".into()),
                turn: rushdino_agent::caller::TurnAuthority::Operator,
                ..vision_ctx
            },
        };
        let local = ExecutionRouter::resolve(&registry, &control).unwrap().tool;
        assert!(local.metadata().source.is_client());
        let reply = local
            .execute_with_context(&control.context, control.arguments)
            .await
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&reply).unwrap(),
            json!({"x":31,"y":41})
        );

        // Disconnect client and verify RuntimeRegistry + ToolRegistry cleanup.
        client_task.abort();
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if gateway.device_status("desktop-test").is_none()
                    && registry.runtimes().devices().is_empty()
                    && registry.get_client("read", Some("desktop-test")).is_none()
                    && registry
                        .get_client("computer_use", Some("desktop-test"))
                        .is_none()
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

    // cargo test -p rushdino-server --lib benchmark_computer_use_rpc -- --ignored --nocapture
    // Time only the connected gateway -> local tool -> gateway path. No model,
    // review, native input, screenshot capture, artificial delay or TLS.
    #[tokio::test]
    #[ignore = "opt-in loopback WebSocket latency benchmark"]
    async fn benchmark_computer_use_rpc() {
        use base64::{engine::general_purpose::STANDARD, Engine};
        use rushdino_client_rpc::{
            computer_use::{Action, Observe},
            TOOL_IMAGE_FIELD,
        };
        use rushdino_local_client::tools::computer_use::ComputerUseTool;
        use std::{sync::LazyLock, time::Instant};

        static SCREEN: LazyLock<Value> = LazyLock::new(|| {
            let image = image::RgbImage::from_pixel(1280, 720, image::Rgb([20, 120, 220]));
            let mut png = std::io::Cursor::new(Vec::new());
            image.write_to(&mut png, image::ImageFormat::Png).unwrap();
            json!({TOOL_IMAGE_FIELD: {
                "mime_type": "image/png", "data_base64": STANDARD.encode(png.into_inner()),
                "width": 1280, "height": 720
            }})
        });
        static CALLS: Mutex<Vec<Action>> = Mutex::new(Vec::new());
        let tmp = tempfile::tempdir().unwrap();
        let fixture = connect_loopback(
            &tmp.path().canonicalize().unwrap(),
            ComputerUseTool(|session, _, action, _| {
                assert_eq!(session, "benchmark");
                let screenshot = matches!(
                    &action,
                    Action::Screenshot { .. }
                        | Action::Execute {
                            observe: Observe::Always,
                            ..
                        }
                );
                CALLS.lock().unwrap().push(action);
                Ok(if screenshot {
                    SCREEN.clone()
                } else {
                    json!({"ok":true})
                })
            }),
        )
        .await;
        assert!(fixture
            .registry
            .get_client("computer_use", Some("desktop-test"))
            .is_some());

        let mut singles = vec![
            json!({"action":"move","x":31,"y":41}),
            json!({"action":"click","x":31,"y":41}),
            json!({"action":"type","text":"hello"}),
            json!({"action":"key","key":"enter"}),
        ];
        let batch = vec![json!({"action":"execute","actions":singles,"observe":"always"})];
        singles.push(json!({"action":"screenshot"}));
        let mut expected = singles.clone();
        expected[1]["button"] = json!("left");
        expected[1]["count"] = json!(1);
        let mut cases = [singles, batch];
        for args in cases.iter_mut().flatten() {
            args["_session_id"] = json!("benchmark");
        }

        const WARMUP: usize = 10;
        const SAMPLES: usize = 100;
        let mut timings = [Vec::new(), Vec::new()];
        for round in 0..WARMUP + SAMPLES {
            // Alternate the first case to distribute scheduling and warm-cache effects.
            for i in [round % 2, 1 - round % 2] {
                let requests = cases[i].clone();
                let mut reply = Value::Null;
                let start = Instant::now();
                for request in requests {
                    reply = fixture
                        .gateway
                        .invoke_tool("desktop-test", "computer_use", request, None)
                        .await
                        .unwrap();
                }
                let elapsed = start.elapsed();
                assert_eq!(reply, *SCREEN);
                let mut calls = CALLS.lock().unwrap();
                assert_eq!(calls.len(), cases[i].len());
                let normalized = match calls.as_slice() {
                    [Action::Execute {
                        actions,
                        observe: Observe::Always,
                        ..
                    }] => {
                        let mut inputs = serde_json::to_value(actions).unwrap();
                        inputs
                            .as_array_mut()
                            .unwrap()
                            .push(json!({"action":"screenshot"}));
                        inputs
                    }
                    singles => serde_json::to_value(singles).unwrap(),
                };
                assert_eq!(normalized.as_array().unwrap(), &expected);
                calls.clear();
                if round >= WARMUP {
                    timings[i].push(elapsed);
                }
            }
        }
        fixture.client_task.abort();
        fixture.server_task.abort();
        eprintln!("loopback ws, synthetic PNG base64 bytes={}, warmup={WARMUP}, samples={SAMPLES} per case", SCREEN[TOOL_IMAGE_FIELD]["data_base64"].as_str().unwrap().len());
        for (i, times) in timings.iter_mut().enumerate() {
            times.sort_unstable();
            let median = (times[SAMPLES / 2 - 1] + times[SAMPLES / 2]) / 2;
            let p95 = times[(SAMPLES * 95).div_ceil(100) - 1];
            eprintln!(
                "{} RPCs/sequence: median={median:?}, p95={p95:?}",
                cases[i].len()
            );
        }
    }

    #[test]
    fn sanitize_skills_and_reject_spoofed_or_oversized_skill_results() {
        let mut raw = vec![
            rushdino_client_rpc::RemoteSkillSummary {
                name: "bad name!".into(),
                description: "invalid".into(),
            },
            rushdino_client_rpc::RemoteSkillSummary {
                name: "valid-one".into(),
                description: "  Good description  ".into(),
            },
            rushdino_client_rpc::RemoteSkillSummary {
                name: "valid-one".into(),
                description: "Duplicate ignored".into(),
            },
            rushdino_client_rpc::RemoteSkillSummary {
                name: "too-long".into(),
                description: "x".repeat(MAX_SKILL_DESCRIPTION_CHARS + 1),
            },
        ];
        for i in 0..300 {
            raw.push(rushdino_client_rpc::RemoteSkillSummary {
                name: format!("s-{i}"),
                description: "ok".into(),
            });
        }
        let cleaned = sanitize_advertised_skills(raw);
        assert_eq!(cleaned.len(), MAX_ADVERTISED_SKILLS);
        assert_eq!(cleaned[0].name, "valid-one");
        assert_eq!(cleaned[0].description, "Good description");

        // Spoofed SkillReadResult from device-b must not satisfy device-a's pending call.
        let gw = AxumClientGateway::new();
        let (tx, mut rx) = oneshot::channel();
        gw.pending_skills.lock().unwrap().insert(
            "req-1".into(),
            PendingSkillCall {
                client_id: "device-a".into(),
                tx,
            },
        );
        gw.resolve_skill_result(
            "device-b",
            "req-1".into(),
            true,
            Some("evil".into()),
            Some("/evil/SKILL.md".into()),
            None,
        );
        assert!(rx.try_recv().is_err());
        assert!(gw.pending_skills.lock().unwrap().contains_key("req-1"));

        // Oversized SkillReadResult from the rightful device is rejected.
        gw.resolve_skill_result(
            "device-a",
            "req-1".into(),
            true,
            Some("x".repeat(MAX_REMOTE_SKILL_BYTES + 1)),
            Some("/a/SKILL.md".into()),
            None,
        );
        let res = rx.try_recv().unwrap();
        assert!(res.unwrap_err().to_string().contains("128 KiB"));
    }
}
