//! A shell command is judged before it runs, by Jev when it answers and else by the detector;
//! a command judged risky waits for the user's OK, asked in the chat with Main.

mod authorize;
mod prompt;

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        atomic::{AtomicU8, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use rushdino_common::jev::JevClient;

use crate::{
    approval_review::Reviewer, runtime_context::ToolExecutionContext,
    system_broker::SharedSystemBroker, tracing::redact::ExcerptRedactor,
};

const JEV_BUDGET: Duration = Duration::from_secs(2);
/// The score from which Jev rates a command risky.
pub const JEV_RISK: f64 = 0.5;
/// The lower bar for a command the detector also flagged: two signals, so a middling score counts.
pub const JEV_RISK_FLAGGED: f64 = 0.3;
const JEV_EXCERPT_BYTES: usize = 4000;

/// The refusal code of a command the user did not allow.
pub const APPROVAL_REJECTED: &str = "approval_rejected";
pub const REVIEW_REJECTED: &str = "review_rejected";
pub const REVIEW_FAILED: &str = "review_failed";

/// The score from which Jev's rating of a command makes it wait for the user.
pub fn bar(flagged: Option<&str>) -> f64 {
    if flagged.is_some() {
        JEV_RISK_FLAGGED
    } else {
        JEV_RISK
    }
}

/// Where an agent's questions are asked: the chat of the run it acts for.
#[derive(Debug, Clone)]
pub struct Chat {
    pub session_id: String,
    pub conversation_id: String,
    pub run_id: Option<String>,
}

impl Chat {
    pub fn of(context: &ToolExecutionContext) -> Option<Self> {
        let (session_id, conversation_id) = match &context.root_chat {
            Some(root) => (root.session_id.clone(), root.conversation_id.clone()),
            None => (context.session_id.clone(), context.conversation_id.clone()?),
        };
        Some(Self {
            session_id: session_id.unwrap_or_else(|| conversation_id.clone()),
            conversation_id,
            run_id: if crate::approval_checkpoint::current().is_some() {
                context.root_run_id.clone().or(context.run_id.clone())
            } else {
                context.run_id.clone().or(context.root_run_id.clone())
            },
        })
    }
}

/// Decides which shell commands need the user's OK and asks.
pub struct Guard {
    pub broker: SharedSystemBroker,
    pub(super) jev: Option<(Arc<JevClient>, ExcerptRedactor)>,
    /// The workspace of an agent that has none of its own.
    pub(super) home: PathBuf,
    /// Whether this host can fence shell commands (ADR 0018); without the fence each one waits
    /// for the user unless it is plainly read-only and reads no file contents.
    pub(super) sandbox: bool,
    pub(super) reviewer: Option<Arc<Reviewer>>,
    pub(super) permission_policy: Arc<AtomicU8>,
    /// The operator's Sandbox switch; off, commands run unfenced without reverting fence-less hosts' strict fallback.
    pub(super) sandbox_switch: Arc<std::sync::atomic::AtomicBool>,
    /// Per-conversation in-memory grants created by `"Allow for this session"`.
    pub(super) session_grants: Mutex<HashMap<String, HashSet<String>>>,
}

/// Authorization selected by trusted run admission, with the original task snapshot when available.
#[derive(Clone, Copy)]
pub enum GuardPolicy<'a> {
    Standard,
    AutoReview { task: Option<&'a str> },
    FullAccess,
}

impl<'a> GuardPolicy<'a> {
    pub fn from_snapshot(policy: crate::caller::PermissionPolicy, task: Option<&'a str>) -> Self {
        match policy {
            crate::caller::PermissionPolicy::Standard => Self::Standard,
            crate::caller::PermissionPolicy::AutoReview => Self::AutoReview { task },
            crate::caller::PermissionPolicy::FullAccess => Self::FullAccess,
        }
    }
}

impl Guard {
    /// With `jev`, every command goes to Jev with `secrets` redacted; `home` is the workspace of an
    /// agent that has none of its own.
    pub fn new(
        broker: SharedSystemBroker,
        jev: Option<Arc<JevClient>>,
        secrets: Vec<String>,
        home: PathBuf,
        sandbox: bool,
    ) -> Arc<Self> {
        Self::new_with_reviewer(broker, jev, secrets, home, sandbox, None)
    }

    pub fn new_with_reviewer(
        broker: SharedSystemBroker,
        jev: Option<Arc<JevClient>>,
        secrets: Vec<String>,
        home: PathBuf,
        sandbox: bool,
        reviewer: Option<Arc<Reviewer>>,
    ) -> Arc<Self> {
        Self::new_with_reviewer_and_policy(
            broker,
            jev,
            secrets,
            home,
            sandbox,
            reviewer,
            Arc::new(AtomicU8::new(0)),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new_with_reviewer_and_policy(
        broker: SharedSystemBroker,
        jev: Option<Arc<JevClient>>,
        secrets: Vec<String>,
        home: PathBuf,
        sandbox: bool,
        reviewer: Option<Arc<Reviewer>>,
        permission_policy: Arc<AtomicU8>,
    ) -> Arc<Self> {
        Self::new_with_switches(
            broker,
            jev,
            secrets,
            home,
            sandbox,
            reviewer,
            permission_policy,
            Arc::new(std::sync::atomic::AtomicBool::new(true)),
        )
    }

    /// Like `new_with_reviewer_and_policy`, following the operator's Sandbox switch too.
    #[allow(clippy::too_many_arguments)]
    pub fn new_with_switches(
        broker: SharedSystemBroker,
        jev: Option<Arc<JevClient>>,
        secrets: Vec<String>,
        home: PathBuf,
        sandbox: bool,
        reviewer: Option<Arc<Reviewer>>,
        permission_policy: Arc<AtomicU8>,
        sandbox_switch: Arc<std::sync::atomic::AtomicBool>,
    ) -> Arc<Self> {
        Arc::new(Self {
            broker,
            jev: jev.map(|client| (client, ExcerptRedactor::new(secrets, JEV_EXCERPT_BYTES))),
            home,
            sandbox,
            reviewer,
            permission_policy,
            sandbox_switch,
            session_grants: Mutex::new(HashMap::new()),
        })
    }

    pub fn has_session_grant(&self, conversation_id: &str, key: &str) -> bool {
        self.session_grants
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(conversation_id)
            .is_some_and(|keys| keys.contains(key))
    }

    pub fn record_session_grant(&self, conversation_id: &str, key: &str) {
        self.session_grants
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(conversation_id.to_owned())
            .or_default()
            .insert(key.to_owned());
    }

    pub fn clear_session_grants(&self, conversation_id: &str) {
        self.session_grants
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(conversation_id);
    }

    /// Whether the next shell command runs in the fence: the host has one and Sandbox is on.
    pub fn sandboxed(&self) -> bool {
        self.sandbox && self.sandbox_switch.load(Ordering::SeqCst)
    }

    /// Snapshot the operator's policy for a shell launch.
    pub fn policy(&self) -> crate::caller::PermissionPolicy {
        match self.permission_policy.load(Ordering::SeqCst) {
            1 => crate::caller::PermissionPolicy::AutoReview,
            2 => crate::caller::PermissionPolicy::FullAccess,
            _ => crate::caller::PermissionPolicy::Standard,
        }
    }
}

#[cfg(test)]
#[path = "danger_tests.rs"]
mod tests;
