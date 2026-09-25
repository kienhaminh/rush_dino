//! Classified readiness probe protocol over the shared bounded runner.
use std::{future::Future, time::Duration};

use rushdino_common::orchestration::{
    parse_probe_reply, FakeProbeConfig, ProbeClass, ProbeOutcome, ProbeTask,
};

use super::{
    completed,
    io::{make_input, model_matches},
    no_launch,
    run::{run_bounded, RawOutcome, EXITED_OK},
    InvocationOutcome, OwnedProcessIdentity, StopSignal,
};

/// Run a configured fake probe after the caller has durably written launch intent.
#[allow(clippy::too_many_arguments)]
pub(in crate::orchestration) async fn invoke<F, Fut, E>(
    config: &FakeProbeConfig,
    class: ProbeClass,
    task: ProbeTask,
    requested_model: Option<&str>,
    timeout: Duration,
    output_limit: usize,
    stop: StopSignal,
    on_spawn: F,
) -> InvocationOutcome
where
    F: FnOnce(OwnedProcessIdentity) -> Fut,
    Fut: Future<Output = Result<(), E>>,
{
    let input = match make_input(&task, requested_model) {
        Some(input) => input,
        None => return no_launch("invalid_probe_input"),
    };
    if config.version != "1" || !config.allowed_classes.contains(&class) {
        return no_launch("probe_class_not_allowed");
    }
    let raw = run_bounded(
        config,
        &["--rushdino-probe-v1", class.as_str()],
        input,
        timeout,
        output_limit,
        stop,
        on_spawn,
    )
    .await;
    let RawOutcome {
        code,
        stdout,
        identity,
        process_stopped,
        effects_known,
    } = raw;
    let Some(identity) = identity else {
        return InvocationOutcome {
            code,
            reply: None,
            identity: None,
            process_stopped,
            effects_known,
        };
    };
    let stdout = match (code, stdout) {
        (EXITED_OK, Some(stdout)) => stdout,
        _ => {
            return InvocationOutcome {
                code: probe_code(code),
                reply: None,
                identity: Some(identity),
                process_stopped,
                effects_known,
            }
        }
    };
    let reply = match parse_probe_reply(&stdout) {
        Ok(reply) => reply,
        Err(_) => return completed("invalid_probe_reply", None, identity, true, effects_known),
    };
    if requested_model.is_some_and(|requested| !model_matches(&reply, requested)) {
        return completed("model_mismatch", Some(reply), identity, true, effects_known);
    }
    let code = match reply.outcome {
        ProbeOutcome::Supported => "probe_supported",
        ProbeOutcome::Refuted => "probe_refuted",
        ProbeOutcome::AuthRequired => "auth_required",
        ProbeOutcome::Blocked => "probe_blocked",
        ProbeOutcome::Unknown => "probe_unknown",
    };
    completed(code, Some(reply), identity, true, effects_known)
}

/// Probe receipts keep their established protocol-specific failure codes.
fn probe_code(code: &'static str) -> &'static str {
    match code {
        "io_failed" => "probe_io_failed",
        "input_failed" => "probe_input_failed",
        "exit_unknown" => "probe_exit_unknown",
        "exit_failed" => "probe_exit_failed",
        other => other,
    }
}
