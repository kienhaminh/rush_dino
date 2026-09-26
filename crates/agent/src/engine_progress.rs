use rushdino_common::Result;

use crate::agent_progress::{build_lanes_from_conversation_store, AgentProgressLane};

impl crate::engine::AgentEngine {
    pub async fn build_agent_progress_lanes(
        &self,
        lookback_minutes: u32,
        per_column: usize,
        active_window_seconds: u32,
    ) -> Result<Vec<AgentProgressLane>> {
        let templates = self.agent_manager.list();
        build_lanes_from_conversation_store(
            self.conversation.as_ref(),
            templates,
            lookback_minutes,
            per_column,
            active_window_seconds,
            chrono::Utc::now(),
        )
        .await
    }
}
