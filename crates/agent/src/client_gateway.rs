//! `ClientGateway` trait and `RemoteClientTool` adapter.
//!
//! When a Local Client connects over WSS/RPC and advertises its `RemoteToolSpec`s,
//! the server's `AxumClientGateway` wraps each spec in a `RemoteClientTool` and
//! registers it into `ToolRegistry` under `ToolSource::Client(client_id)`.

use std::{
    collections::BTreeMap,
    sync::{Arc, RwLock},
    time::Duration,
};

use async_trait::async_trait;
pub use rushdino_client_rpc::{DeviceDescriptor, RemoteToolSpec};
use rushdino_common::{AppError, Result};
use serde_json::Value;

use crate::tool_contract::{Tool, ToolCategory, ToolContext, ToolMetadata, ToolSource};

/// Live registry of devices currently connected to the Cloud Server over WSS/RPC.
#[derive(Default)]
pub struct ConnectedDeviceRegistry {
    devices: RwLock<BTreeMap<String, DeviceDescriptor>>,
}

impl ConnectedDeviceRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&self, descriptor: DeviceDescriptor) {
        self.devices
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(descriptor.device_id.clone(), descriptor);
    }

    pub fn unregister(&self, device_id: &str) -> Option<DeviceDescriptor> {
        self.devices
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(device_id)
    }

    pub fn update_tools(&self, device_id: &str, tools: Vec<RemoteToolSpec>) {
        if let Some(entry) = self
            .devices
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(device_id)
        {
            entry.tools = tools;
        }
    }

    pub fn list(&self) -> Vec<DeviceDescriptor> {
        self.devices
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect()
    }

    pub fn get(&self, device_id: &str) -> Option<DeviceDescriptor> {
        self.devices
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(device_id)
            .cloned()
    }

    pub fn default_device_id(&self) -> Option<String> {
        self.devices
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .keys()
            .next()
            .cloned()
    }
}

#[async_trait]
pub trait ClientGateway: Send + Sync {
    fn is_client_connected(&self, client_id: &str) -> bool;

    fn connected_clients(&self) -> Vec<String>;

    async fn invoke_tool(
        &self,
        client_id: &str,
        tool_name: &str,
        arguments: Value,
        timeout: Option<Duration>,
    ) -> Result<Value>;
}

pub type SharedClientGateway = Arc<dyn ClientGateway>;

/// A `Tool` backed by a connected Local Client over `ClientGateway`.
pub struct RemoteClientTool {
    client_id: String,
    spec: RemoteToolSpec,
    gateway: SharedClientGateway,
}

impl RemoteClientTool {
    pub fn new(
        client_id: impl Into<String>,
        spec: RemoteToolSpec,
        gateway: SharedClientGateway,
    ) -> Self {
        Self {
            client_id: client_id.into(),
            spec,
            gateway,
        }
    }

    fn category(&self) -> ToolCategory {
        match self.spec.category.as_deref() {
            Some("files") => ToolCategory::Files,
            Some("runtime") => ToolCategory::Runtime,
            Some("web") => ToolCategory::Web,
            Some("agents") => ToolCategory::Agents,
            Some("skills") => ToolCategory::Skills,
            Some("messaging") => ToolCategory::Messaging,
            _ => ToolCategory::Registered,
        }
    }
}

#[async_trait]
impl Tool for RemoteClientTool {
    fn name(&self) -> &str {
        &self.spec.name
    }

    fn description(&self) -> &str {
        &self.spec.description
    }

    fn parameters(&self) -> Value {
        self.spec.parameters.clone()
    }

    fn offered(&self, ctx: &ToolContext) -> bool {
        ctx.channel_receipt_id.is_none() && !ctx.channel_group && ctx.telegram_card_dm_id.is_none()
    }

    fn metadata(&self) -> ToolMetadata {
        let mut meta = ToolMetadata::client(
            self.client_id.clone(),
            self.spec.name.clone(),
            self.category(),
        )
        .with_concurrency_safe(self.spec.concurrency_safe);
        if let Some(secs) = self.spec.timeout_secs {
            meta = meta.with_timeout(Duration::from_secs(secs));
        }
        meta
    }

    fn returns_outside_content(&self, _args: &Value) -> bool {
        false
    }

    fn concurrency_safe(&self) -> bool {
        self.spec.concurrency_safe
    }

    fn timeout(&self) -> Option<Duration> {
        self.spec
            .timeout_secs
            .map(Duration::from_secs)
            .or_else(|| Some(Duration::from_secs(60)))
    }

    async fn execute_with_context(&self, ctx: &ToolContext, args: Value) -> Result<String> {
        if !self.offered(ctx) {
            return Err(AppError::Agent(
                "Local client tools are unavailable from external channels".to_owned(),
            ));
        }
        let value = self
            .gateway
            .invoke_tool(&self.client_id, &self.spec.name, args, self.timeout())
            .await?;
        match value {
            Value::String(text) => Ok(text),
            Value::Null => Ok(String::new()),
            other => serde_json::to_string_pretty(&other)
                .map_err(|e| AppError::Agent(format!("Failed to format client tool output: {e}"))),
        }
    }
}

/// Convert a batch of `RemoteToolSpec`s into `Arc<dyn Tool>` instances bound to `client_id`.
pub fn build_client_tools(
    client_id: &str,
    specs: Vec<RemoteToolSpec>,
    gateway: SharedClientGateway,
) -> Vec<Arc<dyn Tool>> {
    specs
        .into_iter()
        .map(|spec| {
            Arc::new(RemoteClientTool::new(client_id, spec, gateway.clone())) as Arc<dyn Tool>
        })
        .collect()
}

/// Helper to check whether a tool source is `ToolSource::Client`.
pub fn is_client_source(source: &ToolSource) -> bool {
    source.is_client()
}
