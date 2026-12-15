use std::{
    path::Path,
    sync::{Arc, Weak},
    time::Duration,
};

use chrono::Utc;
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::Child,
    sync::mpsc,
    time::Instant,
};

use crate::{
    background_process_output::{Stream, LINE_MAX_BYTES},
    tracing::{FailureClass, SpanFinish, SpanStatus},
};

use super::{
    reason,
    types::{Entry, Record, State},
    BackgroundProcesses, ENDED_KEPT, PARTIAL_FLUSH, RECORDS, STOP_GRACE, WAIT_TAIL,
};

/// Asks the owning task to stop `entry` and waits until it has.
pub(super) async fn stop_entry(entry: &Entry, why: &'static str) {
    let mut changes = entry.changed.subscribe();
    let _ = entry.stop.try_send(why);
    let deadline = Instant::now() + STOP_GRACE + Duration::from_secs(5);
    while entry.running() {
        if tokio::time::timeout_at(deadline, changes.changed())
            .await
            .is_err()
        {
            tracing::warn!(id = %entry.id, "background process did not stop in time");
            break;
        }
    }
}

pub(super) async fn supervise(
    registry: Weak<BackgroundProcesses>,
    entry: Arc<Entry>,
    mut child: Child,
    mut stops: mpsc::Receiver<&'static str>,
    deadline: Instant,
    readers: [Option<tokio::task::JoinHandle<()>>; 2],
) {
    let pgid = entry.pgid();
    let idle_deadline = async {
        let Some(idle) = entry.idle_timeout else {
            std::future::pending::<()>().await;
            unreachable!();
        };
        loop {
            let last = *entry
                .last_activity
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let target = last + idle;
            if Instant::now() >= target {
                break;
            }
            tokio::select! {
                () = tokio::time::sleep_until(target) => {
                    let current = *entry
                        .last_activity
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    if current == last {
                        break;
                    }
                }
                () = entry.activity_notify.notified() => {}
            }
        }
    };
    let ended = tokio::select! {
        status = child.wait() => Ok(status),
        Some(why) = stops.recv() => Err(why),
        () = tokio::time::sleep_until(deadline) => Err(reason::LIFETIME),
        () = idle_deadline => Err(reason::IDLE),
    };
    let (status, why) = match ended {
        Ok(status) => (status, None),
        Err(why) => {
            if let Some(registry) = registry.upgrade() {
                if let Err(error) = registry.record_stop(&entry.id).await {
                    tracing::error!(process = %entry.id, %error, "could not record process stop");
                }
            }
            (terminate(&mut child, pgid).await, Some(why))
        }
    };
    // Whatever the shell left behind in its group goes with it.
    kill_group(pgid, Signal::Kill);
    for reader in readers.into_iter().flatten() {
        let abort = reader.abort_handle();
        if tokio::time::timeout(Duration::from_secs(2), reader)
            .await
            .is_err()
        {
            abort.abort();
        }
    }
    let (exit_code, signal) = exit_parts(&status);
    let (state, stop_reason) = {
        let mut current = entry.status.lock().unwrap_or_else(|e| e.into_inner());
        current.exit_code = exit_code;
        current.signal = signal;
        current.ended_at = Some(Utc::now());
        (current.state, current.stop_reason) = match (why, signal) {
            (Some(why), _) => (State::Killed, Some(why.to_owned())),
            (None, Some(_)) => (State::Killed, Some(reason::SIGNAL.to_owned())),
            (None, None) => (State::Exited, None),
        };
        (current.state, current.stop_reason.clone())
    };
    if let Some(trace) = entry.trace.as_ref() {
        let ok = why.is_none() && signal.is_none() && exit_code == Some(0);
        let failure_class = if ok {
            None
        } else if matches!(why, Some(reason::LIFETIME) | Some(reason::IDLE)) {
            Some(FailureClass::Timeout)
        } else if why.is_some() || signal.is_some() {
            Some(FailureClass::Killed)
        } else {
            Some(FailureClass::ToolError)
        };
        let tail: Vec<String> = entry
            .output()
            .select(&crate::background_process_output::Selection {
                tail: Some(WAIT_TAIL),
                ..Default::default()
            })
            .lines
            .into_iter()
            .map(|l| l.text)
            .collect();
        let output_excerpt = (!tail.is_empty()).then(|| tail.join("\n"));
        trace.tracer.finish(SpanFinish {
            span_id: trace.span_id.clone(),
            epoch_id: None,
            status: if ok {
                SpanStatus::Ok
            } else {
                SpanStatus::Error
            },
            failure_class,
            caused_by: None,
            attributes: Some(serde_json::json!({
                "processId": entry.id,
                "state": state,
                "exitCode": exit_code,
                "signal": signal,
                "stopReason": stop_reason,
            })),
            output_excerpt,
            duration_ms: i64::try_from(trace.started.elapsed().as_millis()).unwrap_or(i64::MAX),
        });
    }
    entry.changed.send_modify(|version| *version += 1);
    if let Some(registry) = registry.upgrade() {
        let tail = entry
            .output()
            .select(&crate::background_process_output::Selection {
                tail: Some(WAIT_TAIL),
                ..Default::default()
            })
            .lines
            .into_iter()
            .map(|l| l.text)
            .collect();
        let ended = super::ProcessEnded {
            process: entry.view(),
            tail,
            outcome_unknown: status.is_err(),
        };
        if let Some(pool) = &registry.pool {
            loop {
                match crate::process_wake::finish(pool, &ended).await {
                    Ok(()) => break,
                    Err(error) => {
                        tracing::error!(process = %entry.id, %error, "could not persist process result; retrying");
                        tokio::time::sleep(Duration::from_secs(1)).await;
                    }
                }
            }
        }
        registry.write_records();
        registry.announce_ended(ended);
    }
}

async fn terminate(
    child: &mut Child,
    pgid: Option<i32>,
) -> std::io::Result<std::process::ExitStatus> {
    kill_group(pgid, Signal::Term);
    if pgid.is_none() {
        let _ = child.start_kill();
    }
    match tokio::time::timeout(STOP_GRACE, child.wait()).await {
        Ok(status) => status,
        Err(_) => {
            kill_group(pgid, Signal::Kill);
            let _ = child.start_kill();
            child.wait().await
        }
    }
}

fn exit_parts(status: &std::io::Result<std::process::ExitStatus>) -> (Option<i32>, Option<i32>) {
    let Ok(status) = status else {
        return (None, None);
    };
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        (status.code(), status.signal())
    }
    #[cfg(not(unix))]
    {
        (status.code(), None)
    }
}

#[derive(Clone, Copy)]
enum Signal {
    Term,
    Kill,
}

fn kill_group(pgid: Option<i32>, signal: Signal) {
    #[cfg(unix)]
    if let Some(pgid) = pgid.filter(|pgid| *pgid > 1) {
        let signal = match signal {
            Signal::Term => libc::SIGTERM,
            Signal::Kill => libc::SIGKILL,
        };
        // SAFETY: process_group(0) made the spawned shell the leader of group `pgid`.
        unsafe {
            libc::killpg(pgid, signal);
        }
    }
    #[cfg(not(unix))]
    let _ = (pgid, signal);
}

pub(super) async fn read_stream<R: AsyncRead + Unpin>(
    entry: Arc<Entry>,
    stream: Stream,
    mut reader: R,
) {
    let mut pending: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let read = if pending.is_empty() {
            reader.read(&mut chunk).await
        } else {
            match tokio::time::timeout(PARTIAL_FLUSH, reader.read(&mut chunk)).await {
                Ok(read) => read,
                Err(_) => {
                    entry.push(stream, &std::mem::take(&mut pending));
                    continue;
                }
            }
        };
        let read = match read {
            Ok(0) | Err(_) => break,
            Ok(read) => read,
        };
        entry.note_activity();
        pending.extend_from_slice(&chunk[..read]);
        while let Some(at) = pending.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = pending.drain(..=at).collect();
            entry.push(stream, &line[..line.len() - 1]);
        }
        if pending.len() > LINE_MAX_BYTES {
            entry.push(stream, &std::mem::take(&mut pending));
        }
    }
    if !pending.is_empty() {
        entry.push(stream, &pending);
    }
}

/// Keeps every running process and the newest ended ones.
pub(super) fn prune_ended(entries: &mut Vec<Arc<Entry>>) {
    let ended = entries.iter().filter(|entry| !entry.running()).count();
    let mut excess = ended.saturating_sub(ENDED_KEPT);
    entries.retain(|entry| {
        if excess > 0 && !entry.running() {
            excess -= 1;
            entry.remove_log();
            return false;
        }
        true
    });
}

/// Stops the process groups a server that did not shut down cleanly left in `root`'s records,
/// verifying both PGID membership (including surviving children after leader exit) and the
/// RushDino marker env / start timestamp. Also removes stale `.log` files left behind.
pub(super) fn reap(root: &Path) {
    let path = root.join(RECORDS);
    if let Ok(bytes) = std::fs::read(&path) {
        let records: Vec<Record> = serde_json::from_slice(&bytes).unwrap_or_default();
        let processes = list_ps_processes();
        for record in records {
            let verified = record_matches_live_group(&record, &processes);
            if verified {
                tracing::info!(id = %record.id, pgid = record.pgid, "stopping a background process the previous server left running");
                kill_group(Some(record.pgid), Signal::Kill);
            }
            tracing::info!(id = %record.id, "reconciled process journal from previous server");
        }
        let _ = std::fs::remove_file(path);
    }
    if let Ok(read_dir) = std::fs::read_dir(root) {
        for entry in read_dir.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|ext| ext == "log") {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

#[derive(Debug, Clone)]
struct PsProcess {
    pid: i32,
    pgid: i32,
    uid: u32,
    started: i64,
}

fn list_ps_processes() -> Vec<PsProcess> {
    let Ok(output) = std::process::Command::new("ps")
        .args(["-ax", "-o", "pid=,pgid=,uid=,lstart="])
        .env("LC_ALL", "C")
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(parse_ps_line)
        .collect()
}

fn parse_ps_line(line: &str) -> Option<PsProcess> {
    let parts: Vec<&str> = line.split_whitespace().collect();
    if parts.len() < 8 {
        return None;
    }
    let pid: i32 = parts[0].parse().ok()?;
    let pgid: i32 = parts[1].parse().ok()?;
    let uid: u32 = parts[2].parse().ok()?;
    let date_str = parts[3..].join(" ");
    let naive = chrono::NaiveDateTime::parse_from_str(&date_str, "%a %b %d %H:%M:%S %Y").ok()?;
    let started = naive
        .and_local_timezone(chrono::Local)
        .earliest()?
        .timestamp();
    Some(PsProcess {
        pid,
        pgid,
        uid,
        started,
    })
}

fn record_matches_live_group(record: &Record, processes: &[PsProcess]) -> bool {
    if record.pgid <= 1 {
        return false;
    }
    #[cfg(unix)]
    // SAFETY: `getuid` has no preconditions and always succeeds.
    let current_uid = unsafe { libc::getuid() };
    processes.iter().any(|proc_info| {
        #[cfg(unix)]
        if proc_info.uid != current_uid {
            return false;
        }
        if proc_info.pgid != record.pgid || proc_info.started < record.started - 5 {
            return false;
        }
        process_has_marker(proc_info.pid, &record.id)
            .unwrap_or_else(|| (proc_info.started - record.started).abs() <= 5)
    })
}

fn process_has_marker(pid: i32, record_id: &str) -> Option<bool> {
    let marker_prefix = format!("{}=", super::MARKER_ENV);
    let needle = format!("{marker_prefix}{record_id}");
    #[cfg(target_os = "macos")]
    {
        let output = std::process::Command::new("ps")
            .args(["eww", "-p", &pid.to_string()])
            .env("LC_ALL", "C")
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let row = text.lines().nth(1)?;
        let mut saw_marker_prefix = false;
        let mut env_visible = false;
        for token in row.split_whitespace() {
            if token == needle {
                return Some(true);
            }
            if token.starts_with(&marker_prefix) {
                saw_marker_prefix = true;
            }
            if token.starts_with("PATH=")
                || token.starts_with("USER=")
                || token.starts_with("HOME=")
            {
                env_visible = true;
            }
        }
        if saw_marker_prefix || env_visible {
            return Some(false);
        }
        // SIP-protected Apple binaries (e.g. `/bin/sleep`) hide environment variables in `ps eww`;
        // fall back to UID + PGID + start timestamp matching.
        None
    }
    #[cfg(target_os = "linux")]
    {
        let bytes = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
        Some(
            bytes
                .split(|b| *b == 0)
                .any(|entry| entry == needle.as_bytes()),
        )
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (pid, needle);
        None
    }
}
