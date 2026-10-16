//! Unified spend ledger: every LLM call reserves before it runs and settles on
//! completion, and the global and Project daily caps are checked in the
//! reserving transaction.
mod ledger;
mod metered;

use std::{
    future::Future,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

pub use ledger::{Pricer, SpendLedger};
pub(crate) use metered::pre_reserved_chat;
pub(crate) use metered::precheck_with_model;
pub use metered::{chat, precheck, provider_label, stream_chat};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Interactive,
    Delegation,
    Cron,
    Inbox,
    WorkflowNode,
    Background,
    Experiment,
    Task,
    LearningReview,
}

impl Origin {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Interactive => "interactive",
            Self::Delegation => "delegation",
            Self::Cron => "cron",
            Self::Inbox => "inbox",
            Self::WorkflowNode => "workflow_node",
            Self::Background => "background",
            Self::Experiment => "experiment",
            Self::Task => "task",
            Self::LearningReview => "learning_review",
        }
    }
}

/// How a call is metered: `Usd` for priced API-key calls, the only ones the
/// caps apply to; `Tokens` for subscription/OAuth auth or unpriced models,
/// which are recorded for Metrics and never capped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Metering {
    Usd,
    Tokens,
}

impl Metering {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Usd => "usd",
            Self::Tokens => "tokens",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Allow,
    /// Over the cap, but the operator is present; the call proceeds.
    Warn,
    Deny,
}

#[derive(Debug, Clone)]
pub struct SpendRequest {
    pub reservation_id: String,
    pub origin: Origin,
    pub source_id: Option<String>,
    pub provider: String,
    pub model: String,
    pub subscription: bool,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settlement {
    /// `None` usage stays held at the reservation estimate.
    Finished {
        usage: Option<(u64, u64)>,
    },
    Unknown,
    NoLaunch,
}

pub const BUDGET_EXCEEDED: &str = "budget_exceeded";

pub fn budget_exceeded() -> rushdino_common::AppError {
    rushdino_common::AppError::BudgetExceeded("daily spend cap reached".into())
}

#[derive(Clone)]
pub struct SpendScope {
    ledger: Arc<SpendLedger>,
    origin: Origin,
    source_id: Option<String>,
    warned: Arc<AtomicBool>,
}

impl SpendScope {
    pub fn new(ledger: Arc<SpendLedger>, origin: Origin, source_id: Option<String>) -> Self {
        Self {
            ledger,
            origin,
            source_id,
            warned: Arc::default(),
        }
    }

    pub fn warned(&self) -> bool {
        self.warned.load(Ordering::Relaxed)
    }

    pub fn origin(&self) -> Origin {
        self.origin
    }
}

tokio::task_local! {
    static SCOPE: SpendScope;
}

pub async fn scoped<F: Future>(scope: SpendScope, future: F) -> F::Output {
    SCOPE.scope(scope, future).await
}

/// Keeps an enclosing scope; otherwise meters under `origin`.
pub async fn ensure<F: Future>(
    ledger: &Arc<SpendLedger>,
    origin: Origin,
    source_id: Option<String>,
    future: F,
) -> F::Output {
    match current() {
        Some(scope) => SCOPE.scope(scope, future).await,
        None => {
            SCOPE
                .scope(SpendScope::new(ledger.clone(), origin, source_id), future)
                .await
        }
    }
}

/// Re-attributes nested work (delegations, tool-driven turns) to `origin`.
pub async fn rescope<F: Future>(origin: Origin, source_id: Option<String>, future: F) -> F::Output {
    match current() {
        Some(scope) => {
            SCOPE
                .scope(SpendScope::new(scope.ledger, origin, source_id), future)
                .await
        }
        None => future.await,
    }
}

pub(crate) fn current() -> Option<SpendScope> {
    SCOPE.try_with(Clone::clone).ok()
}
