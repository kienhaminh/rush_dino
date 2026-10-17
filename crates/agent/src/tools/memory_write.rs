use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};

use rushdino_common::{AppError, Result};

use crate::{
    knowledge_graph::KnowledgeGraphAccess,
    memory::MemoryManager,
    observations::{Evidence, NewObservation, ObservationKind, ObservationStore, Provenance},
    project_scope,
    tool_registry::Tool,
    tools::{bash::current_tool_execution_context, workflow::current_tool_call_id},
};

/// The hand-authored files Main may write through `file:` (ADR 0035).
const MAIN_FILES: [&str; 2] = ["SOUL.md", "IDENTITY.md"];

pub struct MemoryWriteTool {
    memory: Arc<MemoryManager>,
    observations: ObservationStore,
    graph: Option<Arc<dyn KnowledgeGraphAccess>>,
}

impl MemoryWriteTool {
    pub fn new(
        memory: Arc<MemoryManager>,
        observations: ObservationStore,
        graph: Option<Arc<dyn KnowledgeGraphAccess>>,
    ) -> Self {
        Self {
            memory,
            observations,
            graph,
        }
    }

    async fn write_main_file(&self, file: &str, content: &str) -> Result<String> {
        let context = current_tool_execution_context();
        if !context
            .as_ref()
            .is_some_and(|context| context.actor_id == "main" && context.delegation_depth == 0)
        {
            return Err(AppError::Validation(
                "Only Main may write a file with memory_write. Omit 'file' to record an Observation."
                    .to_owned(),
            ));
        }
        let name = file.trim().trim_start_matches(['/', '\\']);
        let Some(name) = MAIN_FILES
            .into_iter()
            .find(|allowed| allowed.eq_ignore_ascii_case(name))
        else {
            return Err(AppError::Validation(
                "memory_write can only write SOUL.md and IDENTITY.md. Omit 'file' to record an Observation."
                    .to_owned(),
            ));
        };
        let path = self.memory.write_named(name, content)?;
        if let Some(graph) = &self.graph {
            graph
                .ingest_text("memory", &path.display().to_string(), content, None)
                .await?;
        }
        Ok(format!("written: {}", path.display()))
    }
}

/// Appends `content` as one `agent` Observation in the running turn's scope.
async fn record_agent_note(observations: &ObservationStore, content: &str) -> Result<String> {
    let context = current_tool_execution_context();
    let call_id = current_tool_call_id().unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let run_id = context.as_ref().and_then(|context| context.run_id.clone());
    let observation = observations
        .append(NewObservation {
            source_id: format!(
                "memory_write:{}:{call_id}",
                run_id.as_deref().unwrap_or("-")
            ),
            project_id: project_scope::current()
                .and_then(|scope| scope.project_id().map(str::to_owned)),
            provenance: Provenance::Agent,
            kind: ObservationKind::AgentNote,
            signal: None,
            content: content.to_owned(),
            evidence: Evidence {
                conversation_id: context
                    .as_ref()
                    .and_then(|context| context.conversation_id.clone()),
                run_id,
                tool_call_id: Some(call_id),
                agent_id: context.map(|context| context.actor_id),
                ..Evidence::default()
            },
        })
        .await?;
    Ok(format!(
        "Recorded Observation {}. It is searchable with memory_search now, marked unconsolidated; \
         Dreaming consolidates it later.",
        observation.id
    ))
}

#[async_trait]
impl Tool for MemoryWriteTool {
    fn name(&self) -> &str {
        "memory_write"
    }

    fn description(&self) -> &str {
        "Record something worth remembering (a decision, preference or context) as one \
         Observation. Each call appends; it never edits or replaces earlier memory, and \
         memory_search finds it at once. Main only: pass 'file' (SOUL.md or IDENTITY.md) to \
         write that file instead, e.g. during onboarding: \
         {\"content\": \"# Identity\\n\\nMy name is Aria.\", \"file\": \"IDENTITY.md\"}"
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "content": {
                    "type": "string",
                    "description": "What to remember, or the full file content when 'file' is given"
                },
                "file": {
                    "type": "string",
                    "description": "Main only: SOUL.md or IDENTITY.md. Omit to append an Observation."
                }
            },
            "required": ["content"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let content = args.get("content").and_then(Value::as_str).ok_or_else(|| {
            AppError::Validation(
                "missing required parameter 'content'. \
                 Call as: memory_write({\"content\": \"<what to remember>\"})"
                    .to_owned(),
            )
        })?;
        match args.get("file").and_then(Value::as_str) {
            Some(file) => self.write_main_file(file, content).await,
            None if content.trim().is_empty() => Err(AppError::Validation(
                "content is empty. Pass the fact or preference to remember.".to_owned(),
            )),
            None => record_agent_note(&self.observations, content).await,
        }
    }
}
