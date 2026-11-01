//! What the `rushdino` CLI runs on an agent's behalf: recall, Knowledge search, the inbox and
//! images.
use rushdino_common::{error::RefusalKind, models::DESKTOP_CONVERSATION_ID, AppError, Result};
use serde_json::Value;

use crate::{
    caller::Caller,
    engine::AgentEngine,
    images::{GeneratedImage, ImageRequest},
    observations::ObservationStore,
    project_scope::{self, ProjectScope},
    recall::{history::HistoryRecall, knowledge::KnowledgeRecall, memory::MemoryRecall},
    team_inbox::TeamInbox,
    tools::bash::with_tool_execution_context,
};

impl AgentEngine {
    /// Runs one CLI kind as `caller`, the agent whose shell ran the command, or as trusted Main
    /// in the desktop conversation when an operator ran it. A caller's own Project binds the
    /// scope; `project` applies only to a caller outside one. Each kind runs its plain recall,
    /// search or inbox function, no tool, and its output is returned as produced.
    pub async fn run_agent_tool(
        &self,
        kind: &str,
        args: Value,
        project: Option<String>,
        caller: Option<Caller>,
    ) -> Result<String> {
        if !matches!(kind, "history" | "memory" | "knowledge" | "inbox") {
            return Err(AppError::Validation(format!(
                "kind must be history, memory, knowledge or inbox, not {kind}"
            )));
        }
        // A background session only reads; the inbox sends and takes messages.
        if kind == "inbox" && caller.as_ref().is_some_and(Caller::reads_only) {
            return Err(AppError::Refused {
                kind: RefusalKind::Forbidden,
                code: crate::caller::READ_ONLY,
                message: "a background session only reads; it has no inbox".into(),
            });
        }
        let caller = caller.unwrap_or_else(|| Caller {
            actor: "main".to_owned(),
            conversation: Some(DESKTOP_CONVERSATION_ID.to_owned()),
            turn: crate::caller::Turn::Main,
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
        let run = async {
            match kind {
                "history" => HistoryRecall::new(self.pool.clone()).run(args).await,
                "memory" => {
                    MemoryRecall::new(
                        self.memory.clone(),
                        ObservationStore::new(self.pool.clone()),
                        self.jev.clone(),
                    )
                    .run(args)
                    .await
                }
                "inbox" => {
                    TeamInbox::new(self.message_store.clone(), self.agent_manager.clone())
                        .run(args)
                        .await
                }
                _ => {
                    KnowledgeRecall {
                        pool: self.pool.clone(),
                        memory_root: self.memory.root().clone(),
                        jev: self.jev.clone(),
                        graph: self.knowledge_graph.clone(),
                    }
                    .run(&args)
                    .await
                }
            }
        };
        with_tool_execution_context(caller.context(), project_scope::within(Some(scope), run)).await
    }

    /// Generates one image as `caller`.
    pub async fn generate_image(
        &self,
        request: ImageRequest,
        caller: Option<Caller>,
    ) -> Result<GeneratedImage> {
        self.images.generate(request, caller.as_ref()).await
    }
}
