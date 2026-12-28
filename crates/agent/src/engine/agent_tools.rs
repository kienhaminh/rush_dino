//! Operator-side recall and image operations exposed directly on `AgentEngine`.
use rushdino_common::{models::DESKTOP_CONVERSATION_ID, AppError, Result};
use serde_json::Value;

use crate::{
    caller::Caller,
    engine::AgentEngine,
    images::{GeneratedImage, ImageRequest},
    observations::ObservationStore,
    recall::{history::HistoryRecall, memory::MemoryRecall},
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
            actor: self.agent_manager.get_main().id,
            actor_is_main: true,
            conversation: Some(DESKTOP_CONVERSATION_ID.to_owned()),
            turn: crate::caller::TurnAuthority::Operator,
            ..Caller::default()
        };
        let context = caller.context();
        match kind {
            "history" => {
                HistoryRecall::new(self.pool.clone())
                    .run(&context, args)
                    .await
            }
            _ => {
                MemoryRecall::new(ObservationStore::new(self.pool.clone()))
                    .run(&context, args)
                    .await
            }
        }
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
