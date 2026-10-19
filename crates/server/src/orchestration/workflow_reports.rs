//! Reports Dino is writing for completed Workflows, held until delivery.
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

use super::workflow_store::graph::WorkflowReport;

/// How long delivery waits for a report before posting the plain result.
pub(super) const REPORT_LIMIT: Duration = Duration::from_secs(60);

enum Slot {
    Writing(Instant),
    Done(Option<String>),
}

#[derive(Default)]
pub(super) struct ReportSlots(Mutex<HashMap<String, Slot>>);

impl ReportSlots {
    fn slots(&self) -> std::sync::MutexGuard<'_, HashMap<String, Slot>> {
        self.0.lock().unwrap_or_else(|error| error.into_inner())
    }

    pub(super) fn start(&self, key: &str, at: Instant) {
        self.slots().insert(key.to_owned(), Slot::Writing(at));
    }

    pub(super) fn finish(&self, key: &str, report: Option<String>) {
        self.slots().insert(key.to_owned(), Slot::Done(report));
    }

    pub(super) fn delivered(&self, key: &str) {
        self.slots().remove(key);
    }

    pub(super) fn snapshot(&self, now: Instant) -> HashMap<String, WorkflowReport> {
        self.slots()
            .iter()
            .map(|(key, slot)| {
                let report = match slot {
                    Slot::Writing(at) if now.duration_since(*at) < REPORT_LIMIT => {
                        WorkflowReport::Writing
                    }
                    Slot::Done(Some(text)) => WorkflowReport::Written(text.clone()),
                    Slot::Writing(_) | Slot::Done(None) => WorkflowReport::Unavailable,
                };
                (key.clone(), report)
            })
            .collect()
    }
}

#[cfg(test)]
#[path = "workflow_reports_tests.rs"]
mod tests;
