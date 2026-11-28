//! Operator-side recall and image operations exposed directly on `AgentEngine`.
use rushdino_common::{models::DESKTOP_CONVERSATION_ID, AppError, Result};
use serde_json::Value;

use crate::{
    caller::Caller,
    engine::AgentEngine,
    images::{GeneratedImage, ImageRequest},
    observations::ObservationStore,
    recall::{history::HistoryRecall, memory::MemoryRecall},
    runtime_context::with_tool_execution_context,
};

impl AgentEngine {
    /// Runs operator-side `history` or `memory` recall directly against the runtime stores.
    pub async fn run_operator_search(&self, kind: &str, args: Value) -> Result<String> {
        if !matches!(kind, "history" | "memory") {
            return Err(AppError::Validation(format!(
                "kind must be history or memory, not {kind}"
            )));
        }
        let caller = Caller {
            actor: "main".to_owned(),
            conversation: Some(DESKTOP_CONVERSATION_ID.to_owned()),
            turn: crate::caller::Turn::Main,
            ..Caller::default()
        };
        let run = async {
            match kind {
                "history" => HistoryRecall::new(self.pool.clone()).run(args).await,
                _ => {
                    MemoryRecall::new(
                        self.memory.clone(),
                        ObservationStore::new(self.pool.clone()),
                        self.jev.clone(),
                    )
                    .run(args)
                    .await
                }
            }
        };
        with_tool_execution_context(caller.context(), run).await
    }

    /// Generates one image as `caller`.
    pub async fn generate_image(
        &self,
        request: ImageRequest,
        caller: Option<&Caller>,
    ) -> Result<GeneratedImage> {
        self.images.generate(request, caller).await
    }
}
