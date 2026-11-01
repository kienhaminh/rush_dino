//! The one stop path every trigger uses.
use std::{os::unix::process::ExitStatusExt, sync::Arc, thread, time::Duration};

use serde_json::{json, Value};

use crate::label::Label;

use super::{obj, Phase, State, Supervisor};

const GRACE: Duration = Duration::from_secs(2);
const FORCE_BOUND: Duration = Duration::from_secs(3);

/// The one stop every trigger uses: SIGTERM for the grace, then a forced,
/// confirmed stop of whatever is left.
fn stop_domain(label: &Label) -> (bool, Value) {
    let graceful = label.terminate(GRACE);
    let (confirmed, mut summary) = label.stop(FORCE_BOUND);
    summary["forced"] = json!(summary["killSignals"].as_u64().unwrap_or(0) > 0);
    summary["graceful"] = graceful;
    (confirmed, summary)
}

impl Supervisor {
    pub(super) fn begin_stop(
        self: &Arc<Self>,
        state: &mut State,
        id: &str,
        reason: &str,
        resumed: bool,
    ) -> bool {
        let Some(execution) = state.executions.get_mut(id) else {
            return false;
        };
        if execution.phase != Phase::Running && !(resumed && execution.phase == Phase::Stopping) {
            return false;
        }
        execution.phase = Phase::Stopping;
        execution.stop_reason = Some(reason.to_owned());
        if let Some(session) = execution.session.as_mut() {
            session.close();
        }
        let label = execution.label.clone();
        let _ = state
            .journal
            .append("stopping", obj(json!({"execution": id, "reason": reason})));
        let supervisor = self.clone();
        let id = id.to_owned();
        thread::spawn(move || {
            let (confirmed, summary) = stop_domain(&label);
            let mut state = supervisor.lock();
            let Some(execution) = state.executions.get_mut(&id) else {
                return;
            };
            if let Some(child) = execution.child.as_mut() {
                if let Ok(Some(status)) = child.try_wait() {
                    execution.root_exit =
                        Some(json!({"code": status.code(), "signal": status.signal()}));
                }
            }
            execution.phase = Phase::Stopped;
            let cleanup = if confirmed {
                "confirmed_stopped"
            } else {
                "unconfirmed"
            };
            execution.cleanup = Some(cleanup.to_owned());
            execution.stop = summary.clone();
            let reason = execution.stop_reason.clone();
            let recorded = supervisor.record(
                &mut state,
                "stopped",
                json!({"execution": id, "reason": reason, "cleanup": cleanup, "stop": summary}),
            );
            if !confirmed || !recorded {
                state
                    .blocked
                    .get_or_insert_with(|| "unconfirmed cleanup".to_owned());
            }
        });
        true
    }
}
