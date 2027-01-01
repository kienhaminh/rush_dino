//! Local Client Gateway bridge for the connected RushDino server.
//!
//! Spawns `rushdino_gateway::ConnectionManager` over `/api/ws/client-gateway`
//! with the default local tools and, on supported Macs, computer control.

use std::sync::Arc;

use rushdino_gateway::{
    ConnectionManager, LocalPolicy, LocalToolExecutor, LocalToolRegistry, TaskManager,
    tools::register_default_tools,
};

use crate::client::ApiClient;

#[cfg(target_os = "macos")]
mod computer_use;

pub fn spawn_gateway(
    runtime: &tokio::runtime::Handle,
    api: Arc<ApiClient>,
) -> tokio::task::JoinHandle<()> {
    let registry = Arc::new(LocalToolRegistry::new());
    register_default_tools(&registry);
    #[cfg(target_os = "macos")]
    computer_use::register(&registry);
    let policy = Arc::new(LocalPolicy::default());
    let task_manager = Arc::new(TaskManager::new());
    let executor = Arc::new(LocalToolExecutor::new(registry, policy, task_manager));

    let device_id = format!("desktop-{}", uuid::Uuid::new_v4());
    let device_name = std::env::var("HOSTNAME")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "RushDino Desktop".to_owned());
    let manager = Arc::new(ConnectionManager::new(device_id, device_name, executor));

    runtime.spawn(async move {
        manager
            .run_forever(|| {
                let api = api.clone();
                async move {
                    let request = api.client_gateway_ws_request().map_err(|e| e.message)?;
                    let connector =
                        crate::client::tls::websocket_connector(&request.uri().to_string());
                    let (ws_stream, _) = tokio_tungstenite::connect_async_tls_with_config(
                        request, None, false, connector,
                    )
                    .await
                    .map_err(|e| format!("connect failed: {e}"))?;
                    Ok(ws_stream)
                }
            })
            .await;
    })
}
