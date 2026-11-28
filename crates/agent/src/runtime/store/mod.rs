use std::sync::Arc;

use sqlx::SqlitePool;

use crate::runtime::types::{RunKind, RunOriginMetadata, RunPolicySnapshot, RunState};

#[cfg(test)]
use uuid::Uuid;

mod events;
mod receipts;
mod recovery;
mod runs;

pub use receipts::RunCommandAdmission;
pub(crate) use runs::map_run_row;

#[derive(Debug, Clone)]
pub struct NewRunRecord {
    pub id: String,
    pub kind: RunKind,
    pub state: RunState,
    pub origin: RunOriginMetadata,
    pub session_id: Option<String>,
    pub conversation_id: Option<String>,
    pub title: String,
    pub input_text: Option<String>,
    pub provider: String,
    pub model: String,
    pub fallback_profile_id: Option<String>,
    pub queue_position: Option<i64>,
    pub policy: RunPolicySnapshot,
    pub trace_id: Option<String>,
    pub parent_session_id: Option<String>,
    pub parent_run_id: Option<String>,
    pub selected_skills: Vec<crate::skill_manager::LoadedSkill>,
}

#[derive(Debug, Clone, Default)]
pub enum FieldUpdate<T> {
    #[default]
    Keep,
    Set(T),
    Clear,
}

#[derive(Debug, Clone, Default)]
pub struct RunPatch {
    pub state: Option<RunState>,
    pub output_text: FieldUpdate<String>,
    pub queue_position: FieldUpdate<i64>,
    pub active_tool: FieldUpdate<String>,
    pub policy: Option<RunPolicySnapshot>,
    pub error: FieldUpdate<String>,
    pub abort_requested: Option<bool>,
    pub set_started_at: bool,
    pub set_completed_at: bool,
    pub event_type: Option<String>,
    pub event_message: Option<String>,
    pub event_tool_name: Option<String>,
}

pub struct RunStore {
    pub(crate) pool: Arc<SqlitePool>,
    /// Run reads left to fail as a transient database error.
    #[cfg(test)]
    pub(crate) failing_reads: std::sync::atomic::AtomicUsize,
}

impl RunStore {
    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self {
            pool,
            #[cfg(test)]
            failing_reads: Default::default(),
        }
    }
}

#[cfg(test)]
#[path = "store_recovery_tests.rs"]
mod recovery_tests;

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
