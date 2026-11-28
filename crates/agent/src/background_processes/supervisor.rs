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

use crate::background_process_output::{Stream, LINE_MAX_BYTES};

use super::{
    reason,
    types::{Entry, Record, State},
    BackgroundProcesses, ENDED_KEPT, PARTIAL_FLUSH, RECORDS, STOP_GRACE,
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
    let ended = tokio::select! {
        status = child.wait() => Ok(status),
        Some(why) = stops.recv() => Err(why),
        () = tokio::time::sleep_until(deadline) => Err(reason::LIFETIME),
    };
    let (status, why) = match ended {
        Ok(status) => (status, None),
        Err(why) => (terminate(&mut child, pgid).await, Some(why)),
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
    {
        let mut current = entry.status.lock().unwrap_or_else(|e| e.into_inner());
        current.exit_code = exit_code;
        current.signal = signal;
        current.ended_at = Some(Utc::now());
        (current.state, current.stop_reason) = match (why, signal) {
            (Some(why), _) => (State::Killed, Some(why.to_owned())),
            (None, Some(_)) => (State::Killed, Some(reason::SIGNAL.to_owned())),
            (None, None) => (State::Exited, None),
        };
    }
    entry.changed.send_modify(|version| *version += 1);
    if let Some(registry) = registry.upgrade() {
        registry.write_records();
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
            return false;
        }
        true
    });
}

/// Stops the process groups a server that did not shut down cleanly left in `root`'s records,
/// each only when its leader is still the process that was started then.
pub(super) fn reap(root: &Path) {
    let path = root.join(RECORDS);
    let Ok(bytes) = std::fs::read(&path) else {
        return;
    };
    let records: Vec<Record> = serde_json::from_slice(&bytes).unwrap_or_default();
    for record in records {
        let same = leader_started_at(record.pgid)
            .is_some_and(|started| (started - record.started).abs() <= 5);
        if same {
            tracing::info!(id = %record.id, pgid = record.pgid, "stopping a background process the previous server left running");
            kill_group(Some(record.pgid), Signal::Kill);
        }
    }
    let _ = std::fs::remove_file(path);
}

/// When process `pid` started, in Unix seconds.
fn leader_started_at(pid: i32) -> Option<i64> {
    let output = std::process::Command::new("ps")
        .args(["-o", "lstart=", "-p", &pid.to_string()])
        .env("LC_ALL", "C")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let naive = chrono::NaiveDateTime::parse_from_str(&text, "%a %b %d %H:%M:%S %Y").ok()?;
    Some(
        naive
            .and_local_timezone(chrono::Local)
            .earliest()?
            .timestamp(),
    )
}
