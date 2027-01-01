//! Shared, self-improving long-term memory backed by SQLite + FTS5.
pub mod store;
pub mod types;

pub use store::MemoryStore;
pub use types::{
    MemoryItem, MemoryKind, MemoryQuery, MemoryTier, MemoryUpdate, NewMemory, PruneReport,
    format_memory_block,
};
