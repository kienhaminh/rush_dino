//! Pluggable local tool trait and registry.

use std::{
    collections::BTreeMap,
    sync::{Arc, RwLock},
};

use async_trait::async_trait;
use rushdino_client_rpc::RemoteToolSpec;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::policy::LocalPolicy;

#[derive(Clone)]
pub struct LocalToolContext {
    pub policy: Arc<LocalPolicy>,
    pub cancel: CancellationToken,
    pub request_id: String,
}

#[async_trait]
pub trait LocalTool: Send + Sync {
    fn spec(&self) -> RemoteToolSpec;
    async fn execute(&self, ctx: &LocalToolContext, args: Value) -> Result<Value, String>;
}

#[derive(Default)]
pub struct LocalToolRegistry {
    tools: RwLock<BTreeMap<String, Arc<dyn LocalTool>>>,
}

impl LocalToolRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register<T: LocalTool + 'static>(&self, tool: T) {
        self.insert(Arc::new(tool));
    }

    pub fn insert(&self, tool: Arc<dyn LocalTool>) {
        let name = tool.spec().name;
        self.tools
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(name, tool);
    }

    pub fn get(&self, name: &str) -> Option<Arc<dyn LocalTool>> {
        self.tools
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(name)
            .cloned()
    }

    pub fn specs(&self) -> Vec<RemoteToolSpec> {
        self.tools
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .map(|t| t.spec())
            .collect()
    }

    pub fn names(&self) -> Vec<String> {
        self.tools
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .keys()
            .cloned()
            .collect()
    }
}
