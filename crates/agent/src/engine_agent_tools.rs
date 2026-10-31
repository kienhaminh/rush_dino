//! Tools the `rushdino` CLI runs on an agent's behalf: recall and the inbox.
use rushdino_common::{models::DESKTOP_CONVERSATION_ID, AppError, Result};
use serde_json::Value;

use crate::{
    caller::Caller,
    engine::AgentEngine,
    project_scope::{self, ProjectScope},
    tools::bash::with_tool_execution_context,
};

/// Each CLI kind with the tool it runs.
pub const AGENT_TOOLS: [(&str, &str); 4] = [
    ("history", "conversation_history"),
    ("memory", "memory_search"),
    ("library", "library_search"),
    ("inbox", "agent_inbox"),
];

impl AgentEngine {
    /// Runs one CLI tool as `caller`, the agent whose shell ran the command, or as trusted Main
    /// in the desktop conversation when an operator ran it. A caller's own Project binds the
    /// scope; `project` applies only to a caller outside one. The tool's output is returned as
    /// it produced it.
    pub async fn run_agent_tool(
        &self,
        kind: &str,
        args: Value,
        project: Option<String>,
        caller: Option<Caller>,
    ) -> Result<String> {
        let name = AGENT_TOOLS
            .iter()
            .find(|(alias, _)| *alias == kind)
            .map(|(_, tool)| *tool)
            .ok_or_else(|| {
                AppError::Validation(format!(
                    "kind must be history, memory, library or inbox, not {kind}"
                ))
            })?;
        let tool = self
            .tool_registry()
            .get(name)
            .ok_or_else(|| AppError::NotFound(format!("the {name} tool is not installed")))?;
        let caller = caller.unwrap_or_else(|| Caller {
            actor: "main".to_owned(),
            conversation: Some(DESKTOP_CONVERSATION_ID.to_owned()),
            ..Caller::default()
        });
        let scope = match (&caller.project, project) {
            // An agent cannot read another Project's layer by naming it.
            (Some(own), Some(other)) if *own != other => {
                return Err(AppError::Validation(format!(
                    "this agent works in Project {own}; it cannot read Project {other}"
                )))
            }
            (Some(_), _) => caller.scope(),
            (None, project) => project.map_or(ProjectScope::Main, ProjectScope::Project),
        };
        with_tool_execution_context(
            caller.context(),
            project_scope::within(Some(scope), tool.execute(args)),
        )
        .await
    }
}
