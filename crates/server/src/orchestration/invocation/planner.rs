//! Fixture planner protocol over the shared bounded runner. Only the connection's
//! qualified executable is launched, with a distinct versioned argv.
use std::{future::Future, time::Duration};

use rushdino_common::orchestration::{parse_planner_reply, FakeProbeConfig, PlannerReply};

use super::{
    run::{raw_no_launch, run_bounded, RawOutcome, EXITED_OK},
    OwnedProcessIdentity, StopSignal,
};

/// Sanitized planner result. It carries the parsed envelope, never raw stdout/stderr.
pub(in crate::orchestration) struct PlannerOutcome {
    pub code: &'static str,
    pub reply: Option<PlannerReply>,
    pub identity: Option<OwnedProcessIdentity>,
    pub process_stopped: bool,
    pub effects_known: bool,
}

pub(in crate::orchestration) async fn invoke_planner<F, Fut, E>(
    config: &FakeProbeConfig,
    input: Vec<u8>,
    timeout: Duration,
    output_limit: usize,
    stop: StopSignal,
    on_spawn: F,
) -> PlannerOutcome
where
    F: FnOnce(OwnedProcessIdentity) -> Fut,
    Fut: Future<Output = Result<(), E>>,
{
    let raw = if config.version != "1" {
        raw_no_launch("planner_version_unsupported")
    } else {
        run_bounded(
            config,
            &["--rushdino-plan-v1"],
            input,
            timeout,
            output_limit,
            stop,
            on_spawn,
        )
        .await
    };
    let RawOutcome {
        code,
        stdout,
        identity,
        process_stopped,
        effects_known,
    } = raw;
    let (code, reply) = match (code, stdout) {
        (EXITED_OK, Some(stdout)) => match parse_planner_reply(&stdout) {
            Ok(reply) => ("planner_replied", Some(reply)),
            Err(code) => (code, None),
        },
        ("io_failed", _) => ("planner_io_failed", None),
        ("input_failed", _) => ("planner_input_failed", None),
        ("exit_unknown", _) => ("planner_exit_unknown", None),
        ("exit_failed", _) => ("planner_exit_failed", None),
        (other, _) => (other, None),
    };
    PlannerOutcome {
        code,
        reply,
        identity,
        process_stopped,
        effects_known,
    }
}
