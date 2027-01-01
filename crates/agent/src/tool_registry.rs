//! Minimal tool trait and deterministic registry wired into [`crate::react_loop::ToolExecutor`].
use std::{collections::BTreeMap, sync::Arc};

use crate::provider::types::ToolDefinition;
use async_trait::async_trait;
use rushdino_common::models::ToolCall;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::react_loop::{ToolExecutor, ToolOutput};

/// Deserializes tool arguments into `T`, returning a soft [`ToolOutput::err`] on mismatch.
pub fn parse_args<T: DeserializeOwned>(args: Value) -> Result<T, ToolOutput> {
    serde_json::from_value(args).map_err(|e| ToolOutput::err(format!("invalid arguments: {e}")))
}

/// Single callable tool exposed to the model.
#[async_trait]
pub trait Tool: Send + Sync {
    fn name(&self) -> &str;
    fn description(&self) -> &str;
    fn parameters(&self) -> Value;

    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: self.name().to_owned(),
            description: self.description().to_owned(),
            parameters: self.parameters(),
        }
    }

    async fn execute(&self, args: Value) -> ToolOutput;
}

/// Deterministic registry of tools ordered alphabetically by name so the prompt cache prefix
/// stays stable across turns.
#[derive(Default)]
pub struct ToolRegistry {
    tools: BTreeMap<String, Arc<dyn Tool>>,
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, tool: Arc<dyn Tool>) -> &mut Self {
        self.tools.insert(tool.name().to_owned(), tool);
        self
    }

    pub fn with(mut self, tool: impl Tool + 'static) -> Self {
        self.register(Arc::new(tool));
        self
    }

    pub fn get(&self, name: &str) -> Option<Arc<dyn Tool>> {
        self.tools.get(name).cloned()
    }

    pub fn names(&self) -> Vec<&str> {
        self.tools.keys().map(String::as_str).collect()
    }

    pub fn len(&self) -> usize {
        self.tools.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tools.is_empty()
    }
}

#[async_trait]
impl ToolExecutor for ToolRegistry {
    fn definitions(&self) -> Vec<ToolDefinition> {
        self.tools.values().map(|tool| tool.definition()).collect()
    }

    async fn execute(&self, call: &ToolCall) -> ToolOutput {
        let Some(tool) = self.tools.get(&call.name) else {
            return ToolOutput::err(format!("unknown tool: {}", call.name));
        };
        tool.execute(call.arguments.clone()).await
    }
}
