//! Toolset assembly strictly scoped to the offline dreaming agent (no shell, file, or web tools).
use std::sync::Arc;

use chrono::{DateTime, Utc};

use super::{CurateTool, SessionsTool};
use crate::{memory::MemoryStore, session::SessionStore, tool_registry::ToolRegistry};

/// Builds the dedicated [`ToolRegistry`] for one nightly dream pass (`memory_curate`, `session_read`).
pub fn dream_registry(
    sessions: SessionStore,
    memory: MemoryStore,
    since: Option<DateTime<Utc>>,
) -> ToolRegistry {
    let mut registry = ToolRegistry::new();
    registry
        .register(Arc::new(CurateTool::new(memory)))
        .register(Arc::new(SessionsTool::new(sessions, since)));
    registry
}
