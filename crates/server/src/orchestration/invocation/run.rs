use std::{future::Future, path::Path, time::Duration};

use rushdino_common::orchestration::FakeProbeConfig;
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc,
};
use tokio::{io::AsyncWriteExt, time::Instant};

#[cfg(not(unix))]
use super::process::stop_child;
#[cfg(unix)]
use super::process::{ensure_group_stopped, stop_tree, ProcessGroupGuard};
use super::process::{failed_after_spawn, fixture_command};
use super::{
    io::{abort_and_join, read_bounded, CapturedBytes, MAX_CAPTURE_BYTES},
    OwnedProcessIdentity, StopSignal,
};

/// Process-level result shared by every bounded fixture protocol. `stdout` is
/// present only after a clean, fully reaped exit 0; it is never persisted raw.
pub(super) struct RawOutcome {
    pub code: &'static str,
    pub stdout: Option<Vec<u8>>,
    pub identity: Option<OwnedProcessIdentity>,
    pub process_stopped: bool,
    pub effects_known: bool,
}

/// Neutral code emitted by [`run_bounded`] when the protocol reply may be parsed.
pub(super) const EXITED_OK: &str = "exited_ok";
/// The owner stopped the child because its Work was fenced; usage stays unknown.
pub(in crate::orchestration) const STOP_REQUESTED: &str = "stop_requested";

enum Ended<T> {
    Exited(T),
    TimedOut,
    StopRequested,
}

pub(super) fn raw_no_launch(code: &'static str) -> RawOutcome {
    RawOutcome {
        code,
        stdout: None,
        identity: None,
        process_stopped: true,
        effects_known: true,
    }
}

fn raw_completed(code: &'static str, identity: OwnedProcessIdentity, known: bool) -> RawOutcome {
    RawOutcome {
        code,
        stdout: None,
        identity: Some(identity),
        process_stopped: true,
        effects_known: known,
    }
}

/// Run one configured fixture child after the caller has durably written launch intent.
///
/// The callback receives the child identity immediately after spawn. Its failure is
/// fail-closed: the process group is stopped where possible and the returned effects
/// remain unknown because durable ownership could not be recorded. A raised `stop`
/// signal never spawns, and stops a running child through the same path as timeout.
#[allow(clippy::too_many_arguments)]
pub(super) async fn run_bounded<F, Fut, E>(
    config: &FakeProbeConfig,
    args: &[&str],
    input: Vec<u8>,
    timeout: Duration,
    output_limit: usize,
    stop: StopSignal,
    on_spawn: F,
) -> RawOutcome
where
    F: FnOnce(OwnedProcessIdentity) -> Fut,
    Fut: Future<Output = Result<(), E>>,
{
    run_bounded_in(
        config,
        args,
        input,
        timeout,
        output_limit,
        None,
        stop,
        on_spawn,
    )
    .await
}

/// Run a fixture with an operation-specific working directory while preserving the
/// configured HOME, XDG config, PATH, and fixture context. The override is only a
/// current-directory choice; it never changes argv or the reconstructed environment.
#[allow(clippy::too_many_arguments)]
pub(super) async fn run_bounded_in<F, Fut, E>(
    config: &FakeProbeConfig,
    args: &[&str],
    input: Vec<u8>,
    timeout: Duration,
    output_limit: usize,
    working_directory: Option<&Path>,
    mut stop: StopSignal,
    on_spawn: F,
) -> RawOutcome
where
    F: FnOnce(OwnedProcessIdentity) -> Fut,
    Fut: Future<Output = Result<(), E>>,
{
    let deadline = Instant::now() + timeout.min(Duration::from_millis(config.timeout_ms));
    if *stop.borrow() {
        return raw_no_launch("work_cancelled");
    }
    let mut child =
        match tokio::time::timeout_at(deadline, fixture_command(config, args, working_directory))
            .await
        {
            Ok(Ok(_)) if Instant::now() >= deadline => return raw_no_launch("deadline_expired"),
            Ok(Ok(mut command)) => match command.spawn() {
                Ok(child) => child,
                Err(_) => return raw_no_launch("launch_failed"),
            },
            Ok(Err(code)) => return raw_no_launch(code),
            Err(_) => return raw_no_launch("deadline_expired"),
        };
    let Some(pid) = child.id() else {
        return RawOutcome {
            code: "process_identity_unavailable",
            stdout: None,
            identity: None,
            process_stopped: false,
            effects_known: false,
        };
    };
    // Captured before the child can exit and be reaped, so the marker names this child.
    #[cfg(unix)]
    let start_marker = super::proc_table::start_marker(pid);
    #[cfg(not(unix))]
    let start_marker = None;
    let identity = OwnedProcessIdentity {
        pid,
        invocation_token: uuid::Uuid::new_v4().to_string(),
        start_marker,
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
        let stopped = stop_tree(&mut child, &mut group).await;
        #[cfg(not(unix))]
        let stopped = stop_child(&mut child).await;
        abort_and_join(stdin_task, stdout_task, stderr_task).await;
        return RawOutcome {
            code: "launch_record_failed",
            stdout: None,
            identity: Some(identity),
            process_stopped: stopped,
            effects_known: false,
        };
    }

    let ended = {
        let run = async {
            tokio::join!(
                child.wait(),
                &mut stdin_task,
                &mut stdout_task,
                &mut stderr_task,
            )
        };
        let stop_requested = async {
            // A dropped sender means no owner can request a stop any more.
            if stop.wait_for(|requested| *requested).await.is_err() {
                std::future::pending::<()>().await;
            }
        };
        tokio::select! {
            result = tokio::time::timeout_at(deadline, run) => match result {
                Ok(result) => Ended::Exited(result),
                Err(_) => Ended::TimedOut,
            },
            () = stop_requested => Ended::StopRequested,
        }
    };
    let (status, input_ok, stdout_bytes, capture_ok) = match ended {
        Ended::Exited((status, input_result, stdout_result, stderr_result)) => {
            let input_ok = matches!(input_result, Ok(Ok(())));
            let (stdout, stdout_ok) = match stdout_result {
                Ok(Ok(stdout)) => (stdout, true),
                _ => (CapturedBytes::default(), false),
            };
            let stderr_ok = matches!(stderr_result, Ok(Ok(_)));
            (status.ok(), input_ok, stdout, stdout_ok && stderr_ok)
        }
        ended => {
            #[cfg(unix)]
            let stopped = stop_tree(&mut child, &mut group).await;
            #[cfg(not(unix))]
            let stopped = stop_child(&mut child).await;
            abort_and_join(stdin_task, stdout_task, stderr_task).await;
            return RawOutcome {
                code: if matches!(ended, Ended::StopRequested) {
                    STOP_REQUESTED
                } else {
                    "execution_timeout"
                },
                stdout: None,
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
        return RawOutcome {
            code: "process_tree_unknown",
            stdout: None,
            identity: Some(identity),
            process_stopped: false,
            effects_known: false,
        };
    }
    if forced_descendant_cleanup {
        return raw_completed("process_tree_not_clean", identity, effects_known);
    }
    if exceeded.load(Ordering::Relaxed) {
        return raw_completed("output_limit_exceeded", identity, effects_known);
    }
    if !capture_ok {
        return raw_completed("io_failed", identity, effects_known);
    }
    if !input_ok {
        return raw_completed("input_failed", identity, effects_known);
    }
    let Some(status) = status else {
        return raw_completed("exit_unknown", identity, effects_known);
    };
    if !status.success() {
        return raw_completed("exit_failed", identity, effects_known);
    }
    RawOutcome {
        code: EXITED_OK,
        stdout: Some(stdout_bytes.bytes),
        identity: Some(identity),
        process_stopped: true,
        effects_known,
    }
}
