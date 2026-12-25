//! Minimal 2-layer persistent-bot Heartbeat:
//! 1. Deterministic crash watchdog (`reconcile_stuck_runs`) frees orphaned stuck runs/lanes.
//! 2. Zero-token SQLite backlog gate (`sweep_and_enqueue_wakes`) wakes Main or Peer bots only
//!    when pending work changes or cooldown expires.

mod reconciler;
mod settings;
mod wake;

pub use reconciler::{reconcile_stuck_runs, ReconcileReport, StalledRunFailure, STUCK_RUN_MINUTES};
pub use settings::{
    HeartbeatSettings, HeartbeatSettingsStore, MAX_RECONCILE_INTERVAL_SECS,
    MIN_RECONCILE_INTERVAL_SECS,
};
pub(crate) use wake::backlog_snapshot;
#[cfg(test)]
pub use wake::sweep_and_enqueue_wakes;
pub use wake::{
    record_wake_outcome, sweep_and_enqueue_wakes_with_processes, MIN_ACTED_COOLDOWN_SECS,
};

pub(crate) const SENDER: &str = "heartbeat";
pub(crate) const KIND: &str = "heartbeat";

#[cfg(test)]
mod tests;
