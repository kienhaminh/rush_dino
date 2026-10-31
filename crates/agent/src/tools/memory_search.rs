//! The `memory_search` tool: a thin wrapper over [`MemoryRecall`].
use std::sync::Arc;

use async_trait::async_trait;
use rushdino_common::{jev::JevClient, Result};
use serde_json::{json, Value};

use crate::{
    memory::MemoryManager, observations::ObservationStore, recall::memory::MemoryRecall,
    tool_registry::Tool,
};

pub struct MemorySearchTool(MemoryRecall);

impl MemorySearchTool {
    pub fn new(
        memory: Arc<MemoryManager>,
        observations: ObservationStore,
        jev: Option<Arc<JevClient>>,
    ) -> Self {
        Self(MemoryRecall::new(memory, observations, jev))
    }
}

#[async_trait]
impl Tool for MemorySearchTool {
    fn name(&self) -> &str {
        "memory_search"
    }

    fn concurrency_safe(&self) -> bool {
        true
    }

    fn description(&self) -> &str {
        "Search memory before answering questions about prior work, decisions, preferences, or \
         todos. Results come in labelled layers: `project` (this Project's Memory, inside a \
         Project) or `projects` (each Project's Memory, outside any Project), and `global` (the \
         user's Memory across all work, with matching memory-file excerpts). Each layer has distilled Memory records and Observations not yet consolidated. \
         For Project work, Project Memory wins where the layers conflict; never carry one \
         Project's Memory into another."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "Search terms to look for in memory."
                },
                "layer": {
                    "type": "string",
                    "enum": ["all", "project", "global"],
                    "description": "Which layers to search (default all). Outside a Project, `project` searches every Project."
                },
                "maxResults": {
                    "type": "number",
                    "description": "Maximum results per part of a layer (default 10).",
                    "minimum": 1
                }
            },
            "required": ["query"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        self.0.run(args).await
    }
}
