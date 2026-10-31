//! Read-only recall for the operator surface and the `rushdino search` CLI.
use rushdino_common::{models::DESKTOP_CONVERSATION_ID, AppError, Result};
use serde_json::Value;

use crate::{
    engine::AgentEngine,
    project_scope::{self, ProjectScope},
    tools::bash::{with_tool_execution_context, ToolExecutionContext},
};

/// The recall tools the operator may run directly, each with the tool it runs.
pub const SEARCH_TOOLS: [(&str, &str); 3] = [
    ("history", "conversation_history"),
    ("memory", "memory_search"),
    ("library", "library_search"),
];

impl AgentEngine {
    /// Runs one recall tool as trusted Main in the desktop conversation, scoped to `project`
    /// when given; its JSON result is returned as the tool produced it.
    pub async fn search(&self, kind: &str, args: Value, project: Option<String>) -> Result<String> {
        let name = SEARCH_TOOLS
            .iter()
            .find(|(alias, _)| *alias == kind)
            .map(|(_, tool)| *tool)
            .ok_or_else(|| {
                AppError::Validation(format!(
                    "search kind must be history, memory or library, not {kind}"
                ))
            })?;
        let tool = self
            .tool_registry()
            .get(name)
            .ok_or_else(|| AppError::NotFound(format!("the {name} tool is not installed")))?;
        let context = ToolExecutionContext {
            actor_id: "main".to_owned(),
            session_id: None,
            conversation_id: Some(DESKTOP_CONVERSATION_ID.to_owned()),
            run_id: None,
            delegation_depth: 0,
            workspace_override: None,
            root_run_id: None,
            root_chat: None,
            parent_context: None,
            ws_event_tx: None,
        };
        let scope = project.map_or(ProjectScope::Main, ProjectScope::Project);
        with_tool_execution_context(
            context,
            project_scope::within(Some(scope), tool.execute(args)),
        )
        .await
    }
}
