//! Durable, scoped Board follow-ups, their inbox receipts, and deterministic runtime/task
//! reconciliation (zero LLM tokens when healthy, zero blind audit turns).
use chrono::{DateTime, Duration, Timelike, Utc};

mod reconciler;
mod store;

pub use reconciler::{
    reconcile_runtime_and_tasks, ReconcileReport, StalledRunFailure, MAX_RECONCILE_INTERVAL_SECS,
    MAX_STALL_NUDGES, MIN_RECONCILE_INTERVAL_SECS, STALL_TASK_HOURS, STUCK_RUN_MINUTES,
};
pub(crate) use store::CreateGoal;
pub use store::{HeartbeatSettings, HeartbeatStore, TaskFollowUp};

/// The next installation-wide UTC review boundary, strictly after `now`.
pub(crate) fn next_review(now: DateTime<Utc>) -> DateTime<Utc> {
    now.with_minute(0)
        .and_then(|time| time.with_second(0))
        .and_then(|time| time.with_nanosecond(0))
        .and_then(|time| time.checked_add_signed(Duration::hours(1)))
        .unwrap_or(DateTime::<Utc>::MAX_UTC)
}

pub(crate) const SENDER: &str = "heartbeat";
pub(crate) const KIND: &str = "heartbeat";
pub(crate) const QUEUE_PREFIX: &str = "main@heartbeat:";

#[cfg(test)]
mod tests;
