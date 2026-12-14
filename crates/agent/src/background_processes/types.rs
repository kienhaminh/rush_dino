use std::{
    fs::{File, OpenOptions},
    io::{Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, watch, Notify};
use tokio::time::Instant;

use crate::{
    background_process_output::{Line, Output, Page, Stream, OUTPUT_MAX_BYTES},
    caller::Caller,
    tracing::TraceStore,
};

/// Why a process was stopped.
pub mod reason {
    pub const STOPPED: &str = "stopped";
    pub const LIFETIME: &str = "lifetime";
    pub const IDLE: &str = "idle_timeout";
    pub const RESET: &str = "conversation_reset";
    pub const SHUTDOWN: &str = "server_shutdown";
    pub const SIGNAL: &str = "signal";
    pub const DELEGATION_ENDED: &str = "delegation_ended";
    pub const MISSION_RETIRED: &str = "mission_retired";
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Running,
    /// The command ended by itself.
    Exited,
    /// Stopped, or killed by a signal from outside.
    Killed,
}

/// The agent that started a process, from its caller; the operator's processes have none.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Owner {
    pub actor: String,
    #[serde(default)]
    pub actor_is_main: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root_conversation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    #[serde(skip)]
    pub(super) caller_run: Option<String>,
    /// The pinned mission (a Space file's) the caller worked for, if any.
    #[serde(skip)]
    pub(super) mission: Option<String>,
}

impl Owner {
    pub(super) fn of(caller: &Caller) -> Self {
        Self {
            actor: caller.actor.clone(),
            actor_is_main: caller.actor_is_main,
            conversation: caller.conversation.clone(),
            root_conversation: caller.root_conversation.clone(),
            run: caller.root_run.clone().or_else(|| caller.run.clone()),
            caller_run: caller.run.clone(),
            mission: caller.mission_id.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessView {
    pub id: String,
    pub name: Option<String>,
    pub command: String,
    pub cwd: String,
    pub state: State,
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    pub stop_reason: Option<String>,
    pub pid: Option<u32>,
    pub started_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
    /// When it is stopped if still running.
    pub expires_at: DateTime<Utc>,
    pub owner: Option<Owner>,
    /// The cursor after its newest output line.
    pub cursor: u64,
}

/// A process that ended, with its last output lines, as sent to [`super::BackgroundProcesses::subscribe_ended`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcessEnded {
    pub process: ProcessView,
    pub tail: Vec<String>,
    #[serde(default)]
    pub outcome_unknown: bool,
}

/// A command admitted to run in the background.
pub struct Launch {
    pub command: String,
    pub cwd: PathBuf,
    pub env: Vec<(String, String)>,
    pub name: Option<String>,
    pub lifetime: Option<Duration>,
    pub idle_timeout: Option<Duration>,
    pub owner: Option<Caller>,
    pub tracer: Option<Arc<TraceStore>>,
    /// The OS guard of a bot's process (`crate::shell_runner::guarded_shell`); `None` for the
    /// operator's own processes.
    pub guard: Option<crate::shell_runner::ShellGuard>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogQuery {
    pub tail: Option<usize>,
    pub since: Option<u64>,
    pub grep: Option<String>,
    pub stream: Option<Stream>,
    /// Wait this long for more output first, or until the process ends.
    pub follow_for_secs: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogPage {
    pub process: ProcessView,
    #[serde(flatten)]
    pub page: Page,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct WaitQuery {
    /// A regex an output line must match; without it the wait is for the process to end.
    pub for_output: Option<String>,
    /// Search output from this cursor on; the whole kept output by default.
    pub since: Option<u64>,
    pub timeout_secs: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitResult {
    Matched,
    Exited,
    TimedOut,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WaitOutcome {
    pub outcome: WaitResult,
    /// The line that matched.
    pub line: Option<Line>,
    pub process: ProcessView,
    /// The last lines of output when nothing matched.
    pub tail: Vec<Line>,
}

#[derive(Debug, Clone)]
pub(super) struct Status {
    pub state: State,
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    pub stop_reason: Option<String>,
    pub ended_at: Option<DateTime<Utc>>,
}

pub(super) struct ProcessTrace {
    pub tracer: Arc<TraceStore>,
    pub span_id: String,
    pub started: Instant,
}

pub(super) struct ProcessLog {
    path: PathBuf,
    file: Option<File>,
    bytes: usize,
}

impl ProcessLog {
    pub(super) fn create(path: PathBuf) -> std::io::Result<Self> {
        let mut opts = OpenOptions::new();
        opts.create(true).write(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let file = opts.open(&path)?;
        Ok(Self {
            path,
            file: Some(file),
            bytes: 0,
        })
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    fn format_line(line: &Line) -> String {
        let tag = match line.stream {
            Stream::Stdout => "out",
            Stream::Stderr => "err",
        };
        format!("[{tag}] {}\n", line.text)
    }

    pub(super) fn append(&mut self, output: &Output, latest: &Line) {
        let Some(file) = self.file.as_mut() else {
            return;
        };
        let formatted = Self::format_line(latest);
        if self.bytes + formatted.len() <= OUTPUT_MAX_BYTES {
            if file.write_all(formatted.as_bytes()).is_ok() {
                self.bytes += formatted.len();
                let _ = file.flush();
            }
            return;
        }
        // Compact to at most half the byte budget so steady high-volume output amortizes I/O.
        let target = OUTPUT_MAX_BYTES / 2;
        let mut kept: Vec<String> = Vec::new();
        let mut total = 0usize;
        for line in output.lines().rev() {
            let chunk = Self::format_line(line);
            if total + chunk.len() > target && !kept.is_empty() {
                break;
            }
            total += chunk.len();
            kept.push(chunk);
        }
        kept.reverse();
        if file.seek(SeekFrom::Start(0)).is_err() || file.set_len(0).is_err() {
            return;
        }
        let mut written = 0usize;
        for chunk in &kept {
            if file.write_all(chunk.as_bytes()).is_err() {
                return;
            }
            written += chunk.len();
        }
        let _ = file.flush();
        self.bytes = written;
    }
}

pub(super) struct Entry {
    pub id: String,
    pub name: Option<String>,
    pub command: String,
    pub cwd: PathBuf,
    pub owner: Option<Owner>,
    pub started_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub idle_timeout: Option<Duration>,
    pub last_activity: Mutex<Instant>,
    pub activity_notify: Arc<Notify>,
    pub pid: Option<u32>,
    pub output: Mutex<Output>,
    pub log_file: Mutex<Option<ProcessLog>>,
    pub trace: Option<ProcessTrace>,
    pub status: Mutex<Status>,
    /// Bumped on every output line and state change.
    pub changed: watch::Sender<u64>,
    pub stop: mpsc::Sender<&'static str>,
    /// Set once a read of this process (get, logs, wait) has shown its owner that it ended.
    pub end_seen: std::sync::atomic::AtomicBool,
}

impl Entry {
    pub(super) fn note_activity(&self) {
        *self.last_activity.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
        self.activity_notify.notify_waiters();
    }
    pub(super) fn status(&self) -> Status {
        self.status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub(super) fn running(&self) -> bool {
        self.status().state == State::Running
    }

    /// Notes that a read just showed the process's state: once it has ended, its owner knows.
    pub(super) fn note_read(&self) {
        if !self.running() {
            self.end_seen
                .store(true, std::sync::atomic::Ordering::Release);
        }
    }

    pub(super) fn view(&self) -> ProcessView {
        let status = self.status();
        ProcessView {
            id: self.id.clone(),
            name: self.name.clone(),
            command: self.command.clone(),
            cwd: self.cwd.display().to_string(),
            state: status.state,
            exit_code: status.exit_code,
            signal: status.signal,
            stop_reason: status.stop_reason,
            pid: self.pid,
            started_at: self.started_at,
            ended_at: status.ended_at,
            expires_at: self.expires_at,
            owner: self.owner.clone(),
            cursor: self.output().next_seq(),
        }
    }

    pub(super) fn output(&self) -> std::sync::MutexGuard<'_, Output> {
        self.output.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn push(&self, stream: Stream, bytes: &[u8]) {
        let text = String::from_utf8_lossy(bytes);
        let mut output = self.output();
        output.push(stream, &text);
        if let Some(latest) = output.lines().last() {
            if let Some(log) = self
                .log_file
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_mut()
            {
                log.append(&output, latest);
            }
        }
        self.changed.send_modify(|version| *version += 1);
    }

    pub(super) fn remove_log(&self) {
        let path = {
            let mut guard = self.log_file.lock().unwrap_or_else(|e| e.into_inner());
            guard.take().map(|mut log| {
                log.file.take();
                log.path().to_path_buf()
            })
        };
        if let Some(path) = path {
            let _ = std::fs::remove_file(path);
        }
    }

    pub(super) fn pgid(&self) -> Option<i32> {
        self.pid.and_then(|pid| i32::try_from(pid).ok())
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct Record {
    pub id: String,
    pub pgid: i32,
    pub started: i64,
}
