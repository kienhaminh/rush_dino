use std::sync::Arc;

use chrono::Utc;
use sqlx::SqlitePool;

use rushdino_common::models::Conversation;

pub(crate) mod channel_discussion;
pub mod channel_receipt;
pub mod channel_turn;
pub mod checkpoint;
pub(crate) mod compaction;
pub(crate) mod completion;
mod context;
pub mod context_policy;
pub(crate) mod context_window;
pub mod handoff;
pub(crate) mod idle_compaction;
mod lifecycle;
pub(crate) mod mapper;
mod messages;
pub mod operator_chat;
pub(crate) mod operator_intent;
pub mod reply_surface;
pub(crate) mod storage;
pub mod updates;
pub mod user_input;

#[cfg(test)]
#[allow(unused_imports)]
use context::legacy_model_alias;
#[cfg(test)]
#[allow(unused_imports)]
use rushdino_common::models::Message;
#[cfg(test)]
#[allow(unused_imports)]
use uuid::Uuid;

/// User turns a newly selected model receives from the prior conversation.
pub const SWITCH_CONTEXT_EXCHANGES: usize = 8;

#[derive(Debug, Clone)]
pub struct ConversationRecord {
    pub conversation: Conversation,
    pub archived_at: Option<chrono::DateTime<Utc>>,
}

pub struct ConversationManager {
    pub(super) pool: Arc<SqlitePool>,
    pub(super) commit_notifier: Option<Arc<crate::ConversationCommitNotifier>>,
}

impl ConversationManager {
    pub(crate) fn pool(&self) -> Arc<SqlitePool> {
        self.pool.clone()
    }

    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self {
            pool,
            commit_notifier: None,
        }
    }

    pub fn with_commit_notifier(
        mut self,
        notifier: Arc<crate::ConversationCommitNotifier>,
    ) -> Self {
        self.commit_notifier = Some(notifier);
        self
    }

    pub(crate) fn notify_commit(&self, conversation_id: &str) {
        if let Some(notifier) = &self.commit_notifier {
            notifier.notify_conversation(conversation_id);
        }
    }
}

#[cfg(test)]
#[path = "conversation_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "conversation_model_tests.rs"]
mod model_tests;

#[cfg(test)]
#[path = "conversation_anthropic_tests.rs"]
mod anthropic_tests;
