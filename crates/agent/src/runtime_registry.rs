//! Unified `RuntimeRegistry`: tracks all available execution runtimes (`Cloud Sandbox`
//! and connected `Device`s such as MacBook, Windows, Mac Mini) and their capabilities/tools.

use std::{collections::BTreeMap, sync::RwLock};

use rushdino_client_rpc::{DeviceDescriptor, RemoteToolSpec};
use serde::{Deserialize, Serialize};

pub const CLOUD_RUNTIME_ID: &str = "cloud";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeKind {
    Cloud,
    Device,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeDescriptor {
    pub runtime_id: String,
    pub name: String,
    pub kind: RuntimeKind,
    pub platform: String,
    pub arch: String,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub tools: Vec<RemoteToolSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connected_at_unix: Option<u64>,
}

impl RuntimeDescriptor {
    pub fn cloud() -> Self {
        Self {
            runtime_id: CLOUD_RUNTIME_ID.to_owned(),
            name: "Cloud Sandbox".to_owned(),
            kind: RuntimeKind::Cloud,
            platform: std::env::consts::OS.to_owned(),
            arch: std::env::consts::ARCH.to_owned(),
            capabilities: vec![
                "sandbox".into(),
                "browser".into(),
                "files".into(),
                "mcp".into(),
            ],
            tools: Vec::new(),
            connected_at_unix: None,
        }
    }

    pub fn from_device(device: DeviceDescriptor) -> Self {
        Self {
            runtime_id: device.device_id,
            name: device.device_name,
            kind: RuntimeKind::Device,
            platform: device.platform,
            arch: device.arch,
            capabilities: device.capabilities,
            tools: device.tools,
            connected_at_unix: Some(device.connected_at_unix),
        }
    }
}

pub struct RuntimeRegistry {
    runtimes: RwLock<BTreeMap<String, RuntimeDescriptor>>,
}

impl Default for RuntimeRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl RuntimeRegistry {
    pub fn new() -> Self {
        let mut map = BTreeMap::new();
        map.insert(CLOUD_RUNTIME_ID.to_owned(), RuntimeDescriptor::cloud());
        Self {
            runtimes: RwLock::new(map),
        }
    }

    pub fn register_device(&self, descriptor: DeviceDescriptor) {
        let runtime = RuntimeDescriptor::from_device(descriptor);
        self.runtimes
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(runtime.runtime_id.clone(), runtime);
    }

    pub fn unregister_device(&self, device_id: &str) -> Option<RuntimeDescriptor> {
        if device_id == CLOUD_RUNTIME_ID {
            return None;
        }
        self.runtimes
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(device_id)
    }

    pub fn update_device_tools(&self, device_id: &str, tools: Vec<RemoteToolSpec>) {
        if let Some(entry) = self
            .runtimes
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(device_id)
        {
            if entry.kind == RuntimeKind::Device {
                entry.tools = tools;
            }
        }
    }

    /// All registered runtimes (`Cloud` + online `Device`s).
    pub fn list(&self) -> Vec<RuntimeDescriptor> {
        self.runtimes
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect()
    }

    /// Only online `Device` runtimes.
    pub fn devices(&self) -> Vec<RuntimeDescriptor> {
        self.runtimes
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .filter(|r| r.kind == RuntimeKind::Device)
            .cloned()
            .collect()
    }

    pub fn get(&self, runtime_id: &str) -> Option<RuntimeDescriptor> {
        self.runtimes
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(runtime_id)
            .cloned()
    }

    /// Matches exact `runtime_id` or case-insensitive `name` (e.g. `"macbook"`, `"cloud"`).
    pub fn find(&self, query: &str) -> Option<RuntimeDescriptor> {
        let trimmed = query.trim();
        let guard = self.runtimes.read().unwrap_or_else(|e| e.into_inner());
        if let Some(exact) = guard.get(trimmed) {
            return Some(exact.clone());
        }
        let lower = trimmed.to_ascii_lowercase();
        guard
            .values()
            .find(|r| {
                r.runtime_id.eq_ignore_ascii_case(&lower) || r.name.eq_ignore_ascii_case(&lower)
            })
            .cloned()
    }

    /// Online `Device` runtimes that declare `tool_name`.
    pub fn runtimes_providing(&self, tool_name: &str) -> Vec<RuntimeDescriptor> {
        self.runtimes
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .filter(|r| {
                r.kind == RuntimeKind::Device && r.tools.iter().any(|t| t.name == tool_name)
            })
            .cloned()
            .collect()
    }

    pub fn default_device_id(&self) -> Option<String> {
        self.runtimes
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .find(|r| r.kind == RuntimeKind::Device)
            .map(|r| r.runtime_id.clone())
    }
}
