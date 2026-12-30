//! Unified `RuntimeRegistry`: tracks all available execution runtimes (`Cloud Sandbox`
//! and connected `Device`s such as MacBook, Windows, Mac Mini) and their capabilities/tools.

use std::{
    collections::BTreeMap,
    sync::{Arc, RwLock, Weak},
};

use rushdino_client_rpc::{DeviceDescriptor, RemoteSkillSummary, RemoteToolSpec};
use serde::{Deserialize, Serialize};

use crate::client_gateway::ClientGateway;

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
    #[serde(default)]
    pub skills: Vec<RemoteSkillSummary>,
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
                "browser_user".into(),
                "files".into(),
                "mcp".into(),
            ],
            tools: Vec::new(),
            skills: Vec::new(),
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
            skills: device.skills,
            connected_at_unix: Some(device.connected_at_unix),
        }
    }
}

pub struct RuntimeRegistry {
    runtimes: RwLock<BTreeMap<String, RuntimeDescriptor>>,
    client_gateway: RwLock<Option<Weak<dyn ClientGateway>>>,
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
            client_gateway: RwLock::new(None),
        }
    }

    pub fn set_client_gateway(&self, gateway: Arc<dyn ClientGateway>) {
        *self
            .client_gateway
            .write()
            .unwrap_or_else(|e| e.into_inner()) = Some(Arc::downgrade(&gateway));
    }

    pub fn client_gateway(&self) -> Option<Arc<dyn ClientGateway>> {
        self.client_gateway
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .and_then(Weak::upgrade)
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

    /// Matches exact `runtime_id` or case-insensitive `name` (e.g. `"macbook"`, `"cloud"`).
    pub fn find(&self, query: &str) -> Option<RuntimeDescriptor> {
        let trimmed = query.trim();
        let guard = self.runtimes.read().unwrap_or_else(|e| e.into_inner());
        if let Some(exact) = guard.get(trimmed) {
            return Some(exact.clone());
        }
        guard
            .values()
            .find(|r| {
                r.runtime_id.eq_ignore_ascii_case(trimmed) || r.name.eq_ignore_ascii_case(trimmed)
            })
            .cloned()
    }

    /// Names of online devices that declare `tool_name`.
    pub(crate) fn device_names_providing(&self, tool_name: &str) -> Vec<String> {
        self.runtimes
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .filter(|r| {
                r.kind == RuntimeKind::Device && r.tools.iter().any(|t| t.name == tool_name)
            })
            .map(|r| r.name.clone())
            .collect()
    }

    /// All `(device_name, summary)` pairs advertised by online devices, optionally scoped
    /// to a single `runtime_id`.
    pub(crate) fn device_skills(
        &self,
        runtime_id: Option<&str>,
    ) -> Vec<(String, RemoteSkillSummary)> {
        self.runtimes
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .filter(|r| {
                r.kind == RuntimeKind::Device && runtime_id.is_none_or(|id| r.runtime_id == id)
            })
            .flat_map(|r| {
                r.skills
                    .iter()
                    .cloned()
                    .map(move |skill| (r.name.clone(), skill))
            })
            .collect()
    }

    /// `(device_id, device_name)` pairs of online devices advertising `skill_name`.
    pub(crate) fn devices_providing_skill(&self, skill_name: &str) -> Vec<(String, String)> {
        self.runtimes
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .filter(|r| {
                r.kind == RuntimeKind::Device && r.skills.iter().any(|s| s.name == skill_name)
            })
            .map(|r| (r.runtime_id.clone(), r.name.clone()))
            .collect()
    }
}
