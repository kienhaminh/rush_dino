//! Shared bounded process boundary for explicitly configured fixture probes and planners.

mod io;
mod planner;
mod probe;
mod process;
mod run;

use rushdino_common::orchestration::ProbeReply;

#[cfg(test)]
#[path = "invocation/tests.rs"]
mod tests;

pub(super) use planner::{invoke_planner, PlannerOutcome};
pub(super) use probe::invoke;

/// Identity retained after the OS has successfully started the configured child.
/// `invocation_token` is process-local correlation evidence, not an authority token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct OwnedProcessIdentity {
    pub pid: u32,
    pub invocation_token: String,
}

/// Sanitized adapter result. This type intentionally has no stdout, stderr, or error text.
#[derive(Debug, Clone)]
pub(super) struct InvocationOutcome {
    pub code: &'static str,
    pub reply: Option<ProbeReply>,
    pub identity: Option<OwnedProcessIdentity>,
    pub process_stopped: bool,
    pub effects_known: bool,
}

pub(super) fn no_launch(code: &'static str) -> InvocationOutcome {
    InvocationOutcome {
        code,
        reply: None,
        identity: None,
        process_stopped: true,
        effects_known: true,
    }
}

pub(super) fn completed(
    code: &'static str,
    reply: Option<ProbeReply>,
    identity: OwnedProcessIdentity,
    process_stopped: bool,
    effects_known: bool,
) -> InvocationOutcome {
    InvocationOutcome {
        code,
        reply,
        identity: Some(identity),
        process_stopped,
        effects_known,
    }
}
