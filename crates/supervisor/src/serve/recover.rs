//! Adopting or settling executions an earlier Supervisor journaled.
use std::sync::{atomic::AtomicU64, Arc};

use serde_json::{json, Value};

use crate::{journal::now_ms, label::Label};

use super::{Execution, Output, Phase, Session, Supervisor};

impl Supervisor {
    /// Executions from an earlier Supervisor, by their last journaled
    /// record: settled ones keep their outcome for duplicate detection, a
    /// stop in progress is finished with its reason, and a domain that still
    /// has members by its label is adopted. A domain from another host boot,
    /// or one whose members are gone, ended unobserved.
    pub(super) fn recover(self: &Arc<Self>, records: &[Value], fault: Option<&str>) {
        let mut state = self.lock();
        let generation = json!({"boot": self.boot, "pid": std::process::id(), "helperSha256": self.helper_sha256, "journalFault": fault});
        self.record(&mut state, "generation", generation);
        state.journal_since_ms.get_or_insert_with(now_ms);
        let mut prepared: Vec<(String, Value, Value)> = Vec::new();
        for record in records {
            let execution = record["execution"].as_str().unwrap_or_default().to_owned();
            match record["kind"].as_str().unwrap_or_default() {
                "prepare" => prepared.push((execution, record.clone(), record.clone())),
                "launch" | "launch_failed" | "exited" | "stopping" | "stopped" | "adopted"
                | "lost" => {
                    if let Some(entry) = prepared.iter_mut().find(|(id, _, _)| *id == execution) {
                        entry.2 = record.clone();
                    }
                }
                _ => {}
            }
        }
        for (id, prepare, last) in prepared {
            let kind = last["kind"].as_str().unwrap_or("prepare").to_owned();
            let domain = prepare["domain"].as_str().unwrap_or_default().to_owned();
            let prepared_secs = prepare["atMs"].as_u64().unwrap_or(0) / 1000;
            let mut execution = Execution {
                digest: prepare["digest"].as_str().unwrap_or_default().to_owned(),
                phase: Phase::Stopped,
                receipt: self.receipt(&id, &domain, &prepare),
                launch: json!({"outcome": "launched"}),
                root_exit: None,
                stop_reason: None,
                cleanup: None,
                stop: Value::Null,
                deadline_ms: None,
                output: Output {
                    dir: self.options.home.join("d").join(&domain),
                },
                child: None,
                label: Arc::new(Label::since(&domain, prepared_secs)),
                session: None,
                idle_since: None,
                service: prepare["service"] == true,
            };
            match kind.as_str() {
                "launch_failed" => {
                    execution.phase = Phase::LaunchFailed;
                    execution.launch = last["launch"].clone();
                    execution.cleanup = Some("confirmed_stopped".into());
                }
                "exited" => {
                    execution.phase = Phase::Exited;
                    execution.root_exit = Some(last["rootExit"].clone());
                    execution.cleanup = Some("confirmed_stopped".into());
                }
                "stopped" => {
                    execution.stop_reason = last["reason"].as_str().map(str::to_owned);
                    execution.cleanup = last["cleanup"].as_str().map(str::to_owned);
                    execution.stop = last["stop"].clone();
                }
                "lost" => {
                    execution.lose(last["ended"].as_str().unwrap_or("unobserved"));
                }
                "stopping" => {
                    let reason = last["reason"].as_str().unwrap_or("stopped").to_owned();
                    execution.phase = Phase::Stopping;
                    execution.stop_reason = Some(reason.clone());
                    state.executions.insert(id.clone(), execution);
                    self.begin_stop(&mut state, &id, &reason, true);
                    continue;
                }
                _ => {
                    let recorded = kind != "prepare";
                    execution.launch = json!({"outcome": "launched", "launchRecorded": recorded});
                    if prepare["boot"].as_str() != Some(self.boot.as_str()) {
                        let stop = execution.lose("host_rebooted");
                        self.record(
                            &mut state,
                            "lost",
                            json!({"execution": id, "ended": "host_rebooted", "preparedBoot": prepare["boot"], "stop": stop}),
                        );
                    } else if execution.label.members() == Some(0) {
                        let stop = execution.lose("unobserved");
                        self.record(
                            &mut state,
                            "lost",
                            json!({"execution": id, "ended": "unobserved", "launchRecorded": recorded, "stop": stop}),
                        );
                    } else {
                        execution.phase = Phase::Running;
                        execution.launch["adopted"] = json!(true);
                        execution.deadline_ms = prepare["deadlineMs"].as_u64();
                        if prepare["session"] == true {
                            execution.session = Some(Session {
                                queue: None,
                                pending: Arc::new(AtomicU64::new(0)),
                                digests: Vec::new(),
                                bytes: 0,
                                closed: true,
                            });
                        }
                        let members = execution.label.members();
                        self.record(
                            &mut state,
                            "adopted",
                            json!({"execution": id, "members": members, "launchRecorded": recorded, "deadlineMs": execution.deadline_ms}),
                        );
                        let expired = execution.deadline_ms.is_some_and(|d| now_ms() >= d);
                        state.executions.insert(id.clone(), execution);
                        if expired {
                            self.begin_stop(&mut state, &id, "deadline", false);
                        }
                        continue;
                    }
                }
            }
            state.executions.insert(id, execution);
        }
    }
}
