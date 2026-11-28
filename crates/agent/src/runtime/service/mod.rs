use std::{
    collections::{HashMap, VecDeque},
    sync::{
        atomic::{AtomicU8, Ordering},
        Arc,
    },
};

use sqlx::SqlitePool;
use tokio::sync::{Mutex, Notify};

use rushdino_common::Result;

use crate::runtime::{store::RunStore, RunOriginMetadata, RunSnapshot};

#[cfg(test)]
#[allow(unused_imports)]
use std::time::{Duration, Instant};
#[cfg(test)]
use uuid::Uuid;
#[cfg(test)]
#[allow(unused_imports)]
use crate::runtime::{RunDetail, RunKind, RunListFilter, RunPolicySnapshot, RunState};

mod lanes;
mod lifecycle;
mod queries;
mod transitions;

pub use crate::runtime::store::NewRunRecord;

/// Parameters for submitting an assistant run with full origin metadata.
pub struct AssistantRunParams<'a> {
    pub session_id: &'a str,
    pub conversation_id: &'a str,
    pub title: &'a str,
    pub input_text: &'a str,
    pub provider: &'a str,
    pub model: &'a str,
    pub fallback_profile_id: Option<&'a str>,
    pub origin: RunOriginMetadata,
    pub parent_session_id: Option<&'a str>,
    pub parent_run_id: Option<&'a str>,
    pub selected_skills: &'a [crate::skill_manager::LoadedSkill],
}

#[derive(Debug, Clone)]
pub struct RunCounts {
    pub total: usize,
    pub active: usize,
    pub queued: usize,
    pub blocked: usize,
    pub failed: usize,
}

#[derive(Debug, Clone)]
pub struct AbortRunOutcome {
    pub snapshot: RunSnapshot,
    pub removed_from_queue: bool,
}

/// Assistant runs execute one at a time per conversation so concurrent runs
/// cannot interleave writes to the same history.
#[derive(Debug)]
pub(super) struct ConversationLane {
    pub(super) active_run_id: Option<String>,
    pub(super) queue: VecDeque<String>,
}

impl ConversationLane {
    pub(super) fn new() -> Self {
        Self {
            active_run_id: None,
            queue: VecDeque::new(),
        }
    }
}

pub(super) type Lane = Arc<Mutex<ConversationLane>>;

pub struct AgentRuntime {
    pub(super) store: RunStore,
    /// One lock per lane: work in one conversation never waits on another's database writes.
    /// The map itself is locked only to look a lane up.
    pub(super) lanes: std::sync::Mutex<HashMap<String, Lane>>,
    pub(super) context_lanes: std::sync::Mutex<HashMap<String, std::sync::Weak<Mutex<()>>>>,
    pub(super) waiters: Mutex<HashMap<String, Arc<Notify>>>,
    inbox_notify: Arc<Notify>,
    permission_policy: Arc<AtomicU8>,
    sandbox: Arc<std::sync::atomic::AtomicBool>,
}

impl AgentRuntime {
    pub fn database_pool(&self) -> Arc<SqlitePool> {
        self.store.pool.clone()
    }

    /// Reads admission evidence without resolving today's run defaults or skills.
    pub async fn lookup_run_command(
        &self,
        logical_owner: &str,
        request_id: &str,
        digest: &str,
    ) -> Result<Option<super::store::RunCommandAdmission>> {
        self.store
            .lookup_run_command(logical_owner, request_id, digest)
            .await
    }

    /// Only a new, durably committed reservation permits calling `start_run`.
    pub async fn reserve_run_command(
        &self,
        logical_owner: &str,
        request_id: &str,
        digest: &str,
    ) -> Result<super::store::RunCommandAdmission> {
        self.store
            .reserve_run_command(logical_owner, request_id, digest)
            .await
    }

    /// Saves only the safe admission projection, never the full Run or credentials.
    pub async fn complete_run_command(
        &self,
        logical_owner: &str,
        request_id: &str,
        digest: &str,
        run_id: &str,
        receipt: &serde_json::Value,
    ) -> Result<()> {
        self.store
            .complete_run_command(logical_owner, request_id, digest, run_id, receipt)
            .await
    }

    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self {
            store: RunStore::new(pool),
            lanes: std::sync::Mutex::new(HashMap::new()),
            context_lanes: Default::default(),
            waiters: Mutex::new(HashMap::new()),
            inbox_notify: Arc::new(Notify::new()),
            permission_policy: Arc::new(AtomicU8::new(0)),
            sandbox: Arc::new(std::sync::atomic::AtomicBool::new(true)),
        }
    }

    pub fn permission_policy_handle(&self) -> Arc<AtomicU8> {
        self.permission_policy.clone()
    }

    /// The operator's Sandbox switch; on, agent shells run in the fence where the host has one.
    pub fn sandbox_handle(&self) -> Arc<std::sync::atomic::AtomicBool> {
        self.sandbox.clone()
    }

    pub fn sandbox(&self) -> bool {
        self.sandbox.load(Ordering::Acquire)
    }

    pub fn set_sandbox(&self, on: bool) {
        self.sandbox.store(on, Ordering::Release);
    }

    pub fn set_permission_policy(&self, policy: rushdino_common::config::PermissionPolicy) {
        use rushdino_common::config::PermissionPolicy;
        let value = match policy {
            PermissionPolicy::Standard => 0,
            PermissionPolicy::AutoReview => 1,
            PermissionPolicy::FullAccess => 2,
        };
        self.permission_policy.store(value, Ordering::Release);
    }

    pub(crate) fn inbox_notify(&self) -> Arc<Notify> {
        self.inbox_notify.clone()
    }

    pub async fn reconcile_incomplete_runs(&self, booted_at: &str) -> Result<()> {
        self.store.reconcile_incomplete_runs(booted_at).await
    }

    /// A runtime over a migrated in-memory database, with its pool.
    #[cfg(test)]
    pub(crate) async fn in_memory() -> (Self, Arc<SqlitePool>) {
        let pool = rushdino_common::test_db::memory_pool()
            .await
            .expect("runtime test database");
        let pool = Arc::new(pool);
        (Self::new(pool.clone()), pool)
    }

    /// Fails the next `count` run reads as a transient database error.
    #[cfg(test)]
    pub(crate) fn fail_next_reads(&self, count: usize) {
        self.store
            .failing_reads
            .store(count, std::sync::atomic::Ordering::SeqCst);
    }

    #[cfg(test)]
    pub async fn submit_assistant_run(
        &self,
        session_id: &str,
        conversation_id: &str,
        title: &str,
        input_text: &str,
        provider: &str,
        model: &str,
    ) -> Result<(RunSnapshot, bool)> {
        self.submit_assistant_run_with_origin(AssistantRunParams {
            session_id,
            conversation_id,
            title,
            input_text,
            provider,
            model,
            fallback_profile_id: None,
            origin: RunOriginMetadata::default(),
            parent_session_id: None,
            parent_run_id: None,
            selected_skills: &[],
        })
        .await
    }

    #[cfg(test)]
    async fn submit_assistant_run_with_origin(
        &self,
        p: AssistantRunParams<'_>,
    ) -> Result<(RunSnapshot, bool)> {
        let run_id = Uuid::new_v4().to_string();
        let conversation_id = p.conversation_id.to_owned();
        self.insert_assistant_run(&run_id, p).await?;
        self.start_admitted_run(&run_id, &conversation_id).await
    }
}

#[cfg(test)]
#[path = "service_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "run_command_admission_tests.rs"]
mod run_command_admission_tests;
