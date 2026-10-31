use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};

use rushdino_common::{AppError, Result};

use crate::{
    knowledge_graph::KnowledgeGraphAccess, memory::MemoryManager, tool_registry::Tool,
    tools::bash::current_tool_execution_context,
};

/// The hand-authored files Main may write through `file:` (ADR 0035).
const MAIN_FILES: [&str; 2] = ["SOUL.md", "IDENTITY.md"];

/// Why nothing else is written: Dreaming alone writes derived Memory (ADR 0035).
const NO_MEMORY_WRITES: &str = "memory_write only writes SOUL.md or IDENTITY.md for Main. \
     It does not record memory: say what matters in your reply or a Library Document, and \
     Dreaming learns it from the conversation.";

pub struct MemoryWriteTool {
    memory: Arc<MemoryManager>,
    graph: Option<Arc<dyn KnowledgeGraphAccess>>,
}

impl MemoryWriteTool {
    pub fn new(memory: Arc<MemoryManager>, graph: Option<Arc<dyn KnowledgeGraphAccess>>) -> Self {
        Self { memory, graph }
    }

    async fn write_main_file(&self, file: &str, content: &str) -> Result<String> {
        let context = current_tool_execution_context();
        if !context
            .as_ref()
            .is_some_and(|context| context.actor_id == "main" && context.delegation_depth == 0)
        {
            return Err(AppError::Validation(NO_MEMORY_WRITES.to_owned()));
        }
        let name = file.trim().trim_start_matches(['/', '\\']);
        let Some(name) = MAIN_FILES
            .into_iter()
            .find(|allowed| allowed.eq_ignore_ascii_case(name))
        else {
            return Err(AppError::Validation(NO_MEMORY_WRITES.to_owned()));
        };
        rushdino_common::core_files::check_size(name, content)?;
        let path = self.memory.write_named(name, content)?;
        if let Some(graph) = &self.graph {
            graph
                .ingest_text("memory", &path.display().to_string(), content, None)
                .await?;
        }
        Ok(format!("written: {}", path.display()))
    }
}

#[async_trait]
impl Tool for MemoryWriteTool {
    fn name(&self) -> &str {
        "memory_write"
    }

    fn description(&self) -> &str {
        "Main only: write SOUL.md or IDENTITY.md in full, e.g. during onboarding: \
         {\"content\": \"# Identity\\n\\nMy name is Aria.\", \"file\": \"IDENTITY.md\"}. \
         It writes no other memory; Dreaming learns from the conversation."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "content": {
                    "type": "string",
                    "description": "The full file content"
                },
                "file": {
                    "type": "string",
                    "description": "SOUL.md or IDENTITY.md"
                }
            },
            "required": ["content", "file"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let content = args.get("content").and_then(Value::as_str).ok_or_else(|| {
            AppError::Validation(
                "missing required parameter 'content'. \
                 Call as: memory_write({\"content\": \"<file content>\", \"file\": \"IDENTITY.md\"})"
                    .to_owned(),
            )
        })?;
        match args.get("file").and_then(Value::as_str) {
            Some(file) => self.write_main_file(file, content).await,
            None => Err(AppError::Validation(NO_MEMORY_WRITES.to_owned())),
        }
    }
}
