use std::sync::Arc;

use serde::Serialize;
use tokio::sync::broadcast;

/// A command approval changed state. Command approvals live in
/// persistence; this only tells clients to reload.
#[derive(Debug, Clone, Serialize)]
pub struct CommandApprovalEvent {
    pub approval_id: String,
    pub task_id: String,
    pub state: String,
    pub version: i64,
}

pub struct CommandApprovalEvents {
    events: broadcast::Sender<CommandApprovalEvent>,
}

impl CommandApprovalEvents {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            events: broadcast::channel(256).0,
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<CommandApprovalEvent> {
        self.events.subscribe()
    }

    pub fn notify(&self, event: CommandApprovalEvent) {
        let _ = self.events.send(event);
    }
}
