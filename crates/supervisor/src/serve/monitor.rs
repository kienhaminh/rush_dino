//! The monitor loop: output limits, deadlines, exits, server absence and idle exit.
use std::{
    fs,
    os::unix::process::ExitStatusExt,
    process::Child,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::json;

use crate::journal::now_ms;

use super::{Phase, State, Supervisor};

const MONITOR: Duration = Duration::from_millis(50);
const SERVER_LOSS_MS: u64 = 6_000;
const DRAIN_WAIT: Duration = Duration::from_secs(2);

impl Supervisor {
    pub(super) fn monitor(self: Arc<Self>) {
        loop {
            thread::sleep(MONITOR);
            let mut ended = Vec::new();
            {
                let mut state = self.lock();
                let ids: Vec<String> = state
                    .executions
                    .iter()
                    .filter(|(_, e)| e.phase == Phase::Running)
                    .map(|(id, _)| id.clone())
                    .collect();
                for id in ids {
                    let execution = state.executions.get_mut(&id).expect("listed");
                    if execution.output.truncated() && !execution.service {
                        self.begin_stop(&mut state, &id, "output_limit", false);
                        continue;
                    }
                    if execution.deadline_ms.is_some_and(|d| now_ms() >= d) {
                        self.begin_stop(&mut state, &id, "deadline", false);
                        continue;
                    }
                    if execution.root_exit.is_none() {
                        if let Some(Ok(Some(status))) =
                            execution.child.as_mut().map(Child::try_wait)
                        {
                            execution.root_exit =
                                Some(json!({"code": status.code(), "signal": status.signal()}));
                        }
                    }
                    if execution.root_exit.is_some() || execution.child.is_none() {
                        ended.push((id, execution.label.clone()));
                    }
                }
                self.watch_server(&mut state);
                let idle = state.executions.values().all(|e| !e.phase.active())
                    && state.last_activity.elapsed() >= self.options.idle;
                if idle {
                    let _ = fs::remove_file(self.options.home.join("c"));
                    std::process::exit(0);
                }
            }
            for (id, label) in ended {
                if label.members() != Some(0) {
                    continue;
                }
                let mut state = self.lock();
                let Some(execution) = state.executions.get_mut(&id) else {
                    continue;
                };
                if execution.phase != Phase::Running {
                    continue;
                }
                let drained = execution.output.drained();
                if !drained
                    && execution
                        .idle_since
                        .get_or_insert_with(Instant::now)
                        .elapsed()
                        < DRAIN_WAIT
                {
                    continue;
                }
                if execution.child.is_none() {
                    let mut stop = execution.lose("unobserved");
                    stop["outputDrained"] = json!(drained);
                    execution.stop = stop.clone();
                    self.record(
                        &mut state,
                        "lost",
                        json!({"execution": id, "ended": "unobserved", "stop": stop}),
                    );
                    continue;
                }
                execution.phase = Phase::Exited;
                execution.cleanup = Some("confirmed_stopped".into());
                if let Some(session) = execution.session.as_mut() {
                    session.close();
                }
                let root_exit = execution.root_exit.clone();
                self.record(
                    &mut state,
                    "exited",
                    json!({"execution": id, "rootExit": root_exit, "outputDrained": drained}),
                );
            }
        }
    }

    /// Journals the server's absence once no valid message arrived within
    /// the bound while a domain is active. Absence is not a stop trigger.
    fn watch_server(self: &Arc<Self>, state: &mut State) {
        let active = state.executions.values().any(|e| e.phase.active());
        let silent = now_ms().saturating_sub(state.last_contact_ms);
        if active && !state.server_absent && silent > SERVER_LOSS_MS {
            state.server_absent = true;
            let last = state.last_contact_ms;
            self.record(
                state,
                "server_absent",
                json!({"lastContactMs": last, "boundMs": SERVER_LOSS_MS}),
            );
        }
    }
}
