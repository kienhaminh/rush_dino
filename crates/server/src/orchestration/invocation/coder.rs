//! Fixture coder protocol over the shared bounded runner. The executable and
//! environment remain connection-qualified; only cwd points at the admitted workspace.

use std::{future::Future, path::Path, time::Duration};

use rushdino_common::orchestration::{parse_coder_reply, CoderReply, FakeProbeConfig};

use super::{
    run::{raw_no_launch, run_bounded_in, RawOutcome, EXITED_OK},
    OwnedProcessIdentity, StopSignal,
};

/// Sanitized coder result. It contains the typed envelope, never raw stdout/stderr.
pub(in crate::orchestration) struct CoderOutcome {
    pub code: &'static str,
    pub reply: Option<CoderReply>,
    pub identity: Option<OwnedProcessIdentity>,
    pub process_stopped: bool,
    pub effects_known: bool,
}

pub(in crate::orchestration) async fn invoke_coder<F, Fut, E>(
    config: &FakeProbeConfig,
    workspace: &Path,
    input: Vec<u8>,
    timeout: Duration,
    output_limit: usize,
    stop: StopSignal,
    on_spawn: F,
) -> CoderOutcome
where
    F: FnOnce(OwnedProcessIdentity) -> Fut,
    Fut: Future<Output = Result<(), E>>,
{
    let raw = if config.version != "1" {
        raw_no_launch("coder_version_unsupported")
    } else {
        run_bounded_in(
            config,
            &["--rushdino-code-v1"],
            input,
            timeout,
            output_limit,
            Some(workspace),
            stop,
            on_spawn,
        )
        .await
    };
    into_coder_outcome(raw)
}

fn into_coder_outcome(raw: RawOutcome) -> CoderOutcome {
    let RawOutcome {
        code,
        stdout,
        identity,
        process_stopped,
        effects_known,
    } = raw;
    let (code, reply) = match (code, stdout) {
        (EXITED_OK, Some(stdout)) => match parse_coder_reply(&stdout) {
            Ok(reply) => (
                match reply.outcome {
                    rushdino_common::orchestration::CoderOutcomeKind::Candidate => {
                        "coder_candidate"
                    }
                    rushdino_common::orchestration::CoderOutcomeKind::Blocked => "coder_blocked",
                },
                Some(reply),
            ),
            Err(code) => (code, None),
        },
        ("io_failed", _) => ("coder_io_failed", None),
        ("input_failed", _) => ("coder_input_failed", None),
        ("exit_unknown", _) => ("coder_exit_unknown", None),
        ("exit_failed", _) => ("coder_exit_failed", None),
        (other, _) => (other, None),
    };
    CoderOutcome {
        code,
        reply,
        identity,
        process_stopped,
        effects_known,
    }
}

#[cfg(test)]
#[path = "coder_tests.rs"]
mod tests;
