//! Durable, scoped Board follow-ups and their inbox receipts.
use chrono::{DateTime, Duration, Timelike, Utc};

mod store;
pub(crate) use store::{CreateGoal, Goal, HeartbeatStore};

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
