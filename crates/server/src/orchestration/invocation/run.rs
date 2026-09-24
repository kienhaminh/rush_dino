use std::{future::Future, time::Duration};

use rushdino_common::orchestration::{
    parse_probe_reply, FakeProbeConfig, ProbeClass, ProbeOutcome, ProbeTask,
};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc,
};
use tokio::{io::AsyncWriteExt, time::Instant};

#[cfg(not(unix))]
use super::process::stop_child;
#[cfg(unix)]
use super::process::{ensure_group_stopped, stop_group_and_reap, ProcessGroupGuard};
use super::process::{failed_after_spawn, probe_command};
use super::{
    completed,
    io::{
        abort_and_join, make_input, model_matches, read_bounded, CapturedBytes, MAX_CAPTURE_BYTES,
    },
    no_launch, InvocationOutcome, OwnedProcessIdentity,
};

/// Run a configured fake probe after the caller has durably written launch intent.
///
/// The callback receives the child identity immediately after spawn. Its failure is
/// fail-closed: the process group is stopped where possible and the returned effects
/// remain unknown because durable ownership could not be recorded.
pub(in crate::orchestration) async fn invoke<F, Fut, E>(
    config: &FakeProbeConfig,
    class: ProbeClass,
    task: ProbeTask,
    requested_model: Option<&str>,
    timeout: Duration,
    output_limit: usize,
    on_spawn: F,
) -> InvocationOutcome
where
    F: FnOnce(OwnedProcessIdentity) -> Fut,
    Fut: Future<Output = Result<(), E>>,
{
    let deadline = Instant::now() + timeout.min(Duration::from_millis(config.timeout_ms));
    let input = match make_input(&task, requested_model) {
        Some(input) => input,
        None => return no_launch("invalid_probe_input"),
    };
    if config.version != "1" || !config.allowed_classes.contains(&class) {
        return no_launch("probe_class_not_allowed");
    }
    let mut child = match tokio::time::timeout_at(deadline, probe_command(config, class)).await {
        Ok(Ok(_)) if Instant::now() >= deadline => return no_launch("deadline_expired"),
        Ok(Ok(mut command)) => match command.spawn() {
            Ok(child) => child,
            Err(_) => return no_launch("launch_failed"),
        },
        Ok(Err(code)) => return no_launch(code),
        Err(_) => return no_launch("deadline_expired"),
    };
    let Some(pid) = child.id() else {
        return InvocationOutcome {
            code: "process_identity_unavailable",
            reply: None,
            identity: None,
            process_stopped: false,
            effects_known: false,
        };
    };
    let identity = OwnedProcessIdentity {
        pid,
        invocation_token: uuid::Uuid::new_v4().to_string(),
    };
    #[cfg(unix)]
    let mut group = ProcessGroupGuard::new(pid);

    // Take the pipes before the callback so the child cannot deadlock while its
    // identity is being committed. Capture is bounded and stderr is discarded.
    let Some(stdin) = child.stdin.take() else {
        return failed_after_spawn(
            &mut child,
            #[cfg(unix)]
            &mut group,
            identity,
        )
        .await;
    };
    let Some(stdout) = child.stdout.take() else {
        return failed_after_spawn(
            &mut child,
            #[cfg(unix)]
            &mut group,
            identity,
        )
        .await;
    };
    let Some(stderr) = child.stderr.take() else {
        return failed_after_spawn(
            &mut child,
            #[cfg(unix)]
            &mut group,
            identity,
        )
        .await;
    };

    let cap = output_limit
        .min(usize::try_from(config.max_output_bytes).unwrap_or(usize::MAX))
        .min(MAX_CAPTURE_BYTES);
    let total_read = Arc::new(AtomicUsize::new(0));
    let exceeded = Arc::new(AtomicBool::new(false));
    let mut stdout_task = tokio::spawn(read_bounded(
        stdout,
        cap,
        total_read.clone(),
        exceeded.clone(),
        true,
    ));
    let mut stderr_task = tokio::spawn(read_bounded(
        stderr,
        cap,
        total_read,
        exceeded.clone(),
        false,
    ));
    let mut stdin_task = tokio::spawn(async move {
        let mut stdin = stdin;
        stdin.write_all(&input).await?;
        stdin.shutdown().await
    });

    let callback = tokio::time::timeout_at(deadline, on_spawn(identity.clone())).await;
    if !matches!(callback, Ok(Ok(()))) {
        #[cfg(unix)]
        let stopped = stop_group_and_reap(&mut child, &mut group).await;
        #[cfg(not(unix))]
        let stopped = stop_child(&mut child).await;
        abort_and_join(stdin_task, stdout_task, stderr_task).await;
        return InvocationOutcome {
            code: "launch_record_failed",
            reply: None,
            identity: Some(identity),
            process_stopped: stopped,
            effects_known: false,
        };
    }

    let run = async {
        tokio::join!(
            child.wait(),
            &mut stdin_task,
            &mut stdout_task,
            &mut stderr_task,
        )
    };
    let run_result = tokio::time::timeout_at(deadline, run).await;
    let (status, input_ok, stdout_bytes, capture_ok) = match run_result {
        Ok((status, input_result, stdout_result, stderr_result)) => {
            let input_ok = matches!(input_result, Ok(Ok(())));
            let (stdout, stdout_ok) = match stdout_result {
                Ok(Ok(stdout)) => (stdout, true),
                _ => (CapturedBytes::default(), false),
            };
            let stderr_ok = matches!(stderr_result, Ok(Ok(_)));
            (status.ok(), input_ok, stdout, stdout_ok && stderr_ok)
        }
        Err(_) => {
            #[cfg(unix)]
            let stopped = stop_group_and_reap(&mut child, &mut group).await;
            #[cfg(not(unix))]
            let stopped = stop_child(&mut child).await;
            abort_and_join(stdin_task, stdout_task, stderr_task).await;
            return InvocationOutcome {
                code: "execution_timeout",
                reply: None,
                identity: Some(identity),
                process_stopped: stopped,
                effects_known: false,
            };
        }
    };

    #[cfg(unix)]
    let (process_stopped, forced_descendant_cleanup) =
        ensure_group_stopped(&mut child, &mut group).await;
    #[cfg(not(unix))]
    // Without process-group signaling there is no proof that descendants stopped.
    let (process_stopped, forced_descendant_cleanup) = (false, true);
    let effects_known = process_stopped;

    if !process_stopped {
        return InvocationOutcome {
            code: "process_tree_unknown",
            reply: None,
            identity: Some(identity),
            process_stopped: false,
            effects_known: false,
        };
    }
    if forced_descendant_cleanup {
        return completed(
            "process_tree_not_clean",
            None,
            identity,
            true,
            effects_known,
        );
    }
    if exceeded.load(Ordering::Relaxed) {
        return completed("output_limit_exceeded", None, identity, true, effects_known);
    }
    if !capture_ok {
        return completed("probe_io_failed", None, identity, true, effects_known);
    }
    if !input_ok {
        return completed("probe_input_failed", None, identity, true, effects_known);
    }
    let Some(status) = status else {
        return completed("probe_exit_unknown", None, identity, true, effects_known);
    };
    if !status.success() {
        return completed("probe_exit_failed", None, identity, true, effects_known);
    }

    let reply = match parse_probe_reply(&stdout_bytes.bytes) {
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
