//! Conversation session lifecycle: turn orchestration, context compaction, and storage.
pub mod compaction;
pub mod core;
pub mod snapshot;
pub mod store;

pub use compaction::{CompactionConfig, CompactionResult};
pub use core::Session;
pub use snapshot::{ContextDelta, ContextSnapshot};
pub use store::{CompactionState, LoadedSession, SessionMeta, SessionStore, StoredMessage};
