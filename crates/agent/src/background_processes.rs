//! Background processes (ADR 0060): long-running shell commands, such as dev servers, watchers
//! and long test runs, that an agent starts and keeps working past. The server holds them, so
//! they outlive the `bash` call that started them; the caller reads their output, waits for a
//! line, and stops them. Admission (risk check, fence, workspace) is
//! `AgentEngine::start_background_process`; this registry runs, observes and stops them.
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant as StdInstant},
};

use chrono::{DateTime, Utc};
use regex::Regex;
use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::{Child, Command},
    sync::{mpsc, watch},
    time::Instant,
};

pub use crate::background_process_output::{Line, Page, Stream};
use crate::{
    background_process_output::{Output, Selection, LINE_MAX_BYTES},
    caller::Caller,
    seatbelt::Fence,
};

/// How long a process runs when its start names no lifetime.
pub const DEFAULT_LIFETIME: Duration = Duration::from_secs(4 * 3600);
/// The longest lifetime a start may name.
pub const MAX_LIFETIME: Duration = Duration::from_secs(24 * 3600);
/// How long a stop waits after SIGTERM before it kills the process group.
pub const STOP_GRACE: Duration = Duration::from_secs(5);
/// Processes running at once, across every caller.
pub const MAX_RUNNING: usize = 32;
/// The longest a wait or a followed read blocks.
pub const MAX_WAIT: Duration = Duration::from_secs(3600);
/// Ended processes kept for reading, newest first.
const ENDED_KEPT: usize = 50;
/// A partial line with no newline after this long is kept as a line.
const PARTIAL_FLUSH: Duration = Duration::from_millis(200);
/// Lines a read with neither `tail` nor `since` returns.
const DEFAULT_TAIL: usize = 100;
/// Lines a failed wait returns, to show why.
const WAIT_TAIL: usize = 20;
/// The running processes' groups, so a server that crashed has its leftovers stopped on restart.
const RECORDS: &str = "running.json";
/// Set in every background process's environment to its ID.
pub const MARKER_ENV: &str = "RUSHDINO_BACKGROUND_PROCESS";

/// Why a process was stopped.
pub mod reason {
    pub const STOPPED: &str = "stopped";
    pub const KILL_SWITCH: &str = "kill_switch";
    pub const LIFETIME: &str = "lifetime";
    pub const RESET: &str = "conversation_reset";
    pub const SHUTDOWN: &str = "server_shutdown";
    pub const SIGNAL: &str = "signal";
    pub const DELEGATION_ENDED: &str = "delegation_ended";
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Running,
    /// The command ended by itself.
    Exited,
    /// Stopped, or killed by a signal from outside.
    Killed,
}

/// The agent that started a process, from its caller; the operator's processes have none.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Owner {
    pub actor: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root_conversation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    #[serde(skip)]
    caller_run: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
}

impl Owner {
    fn of(caller: &Caller) -> Self {
        Self {
            actor: caller.actor.clone(),
            conversation: caller.conversation.clone(),
            root_conversation: caller.root_conversation.clone(),
            run: caller.root_run.clone().or_else(|| caller.run.clone()),
            caller_run: caller.run.clone(),
            project: caller.project.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessView {
    pub id: String,
    pub name: Option<String>,
    pub command: String,
    pub cwd: String,
    /// Whether it runs inside the shell fence (ADR 0018).
    pub fenced: bool,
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

/// A command admitted to run in the background.
pub struct Launch {
    pub command: String,
    pub cwd: PathBuf,
    /// The fence it runs in; none where the fence is unavailable or for the operator.
    pub fence: Option<Fence>,
    pub env: Vec<(String, String)>,
    pub name: Option<String>,
    pub lifetime: Option<Duration>,
    pub owner: Option<Caller>,
    /// The caller token in `env`; held until the process ends, which revokes it (ADR 0061).
    pub caller_token: Option<crate::caller_tokens::CallerToken>,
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

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WaitQuery {
    /// A regex an output line must match; without it the wait is for the process to end.
    pub for_output: Option<String>,
    /// Search output from this cursor on; the whole kept output by default.
    pub since: Option<u64>,
    pub timeout_secs: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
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
struct Status {
    state: State,
    exit_code: Option<i32>,
    signal: Option<i32>,
    stop_reason: Option<String>,
    ended_at: Option<DateTime<Utc>>,
}

struct Entry {
    id: String,
    name: Option<String>,
    command: String,
    cwd: PathBuf,
    fenced: bool,
    owner: Option<Owner>,
    started_at: DateTime<Utc>,
    started_instant: StdInstant,
    expires_at: DateTime<Utc>,
    pid: Option<u32>,
    output: Mutex<Output>,
    status: Mutex<Status>,
    /// Bumped on every output line and state change.
    changed: watch::Sender<u64>,
    stop: mpsc::Sender<&'static str>,
}

impl Entry {
    fn status(&self) -> Status {
        self.status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn running(&self) -> bool {
        self.status().state == State::Running
    }

    fn view(&self) -> ProcessView {
        let status = self.status();
        ProcessView {
            id: self.id.clone(),
            name: self.name.clone(),
            command: self.command.clone(),
            cwd: self.cwd.display().to_string(),
            fenced: self.fenced,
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

    fn output(&self) -> std::sync::MutexGuard<'_, Output> {
        self.output.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn push(&self, stream: Stream, bytes: &[u8]) {
        let text = crate::caller_tokens::redact(&String::from_utf8_lossy(bytes));
        self.output().push(stream, &text);
        self.changed.send_modify(|version| *version += 1);
    }

    fn pgid(&self) -> Option<i32> {
        self.pid.and_then(|pid| i32::try_from(pid).ok())
    }
}

#[derive(Serialize, Deserialize)]
struct Record {
    id: String,
    pgid: i32,
    started: i64,
}

/// The server's background processes, in memory: they die with the server, which stops them at
/// shutdown and stops a crashed server's leftovers when it starts again.
pub struct BackgroundProcesses {
    root: PathBuf,
    entries: Mutex<Vec<Arc<Entry>>>,
}

impl BackgroundProcesses {
    /// A registry keeping its records under `root`; stops the process groups a previous server
    /// left running there.
    pub fn new(root: PathBuf) -> Arc<Self> {
        reap(&root);
        Arc::new(Self {
            root,
            entries: Mutex::new(Vec::new()),
        })
    }

    /// Stops every process each time `engaged` turns true (the kill switch).
    pub fn watch_kill_switch(self: &Arc<Self>, mut engaged: watch::Receiver<Option<StdInstant>>) {
        let registry = Arc::downgrade(self);
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        handle.spawn(async move {
            loop {
                let cutoff = *engaged.borrow_and_update();
                if let Some(cutoff) = cutoff {
                    let Some(registry) = registry.upgrade() else {
                        return;
                    };
                    let targets: Vec<_> = registry
                        .entries()
                        .iter()
                        .filter(|entry| entry.running() && entry.started_instant <= cutoff)
                        .cloned()
                        .collect();
                    let stopped = targets.len();
                    futures::future::join_all(
                        targets
                            .iter()
                            .map(|entry| stop_entry(entry, reason::KILL_SWITCH)),
                    )
                    .await;
                    if stopped > 0 {
                        tracing::info!(stopped, "kill switch stopped background processes");
                    }
                }
                if engaged.changed().await.is_err() {
                    return;
                }
            }
        });
    }

    fn entries(&self) -> std::sync::MutexGuard<'_, Vec<Arc<Entry>>> {
        self.entries.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Starts `launch` in its own process group, with stdout and stderr kept as numbered lines.
    pub fn start(self: &Arc<Self>, launch: Launch) -> Result<ProcessView> {
        if launch.command.trim().is_empty() {
            return Err(AppError::Validation("command is required".into()));
        }
        if let Some(name) = &launch.name {
            validate_name(name)?;
        }
        let lifetime = launch.lifetime.unwrap_or(DEFAULT_LIFETIME);
        if lifetime.is_zero() || lifetime > MAX_LIFETIME {
            return Err(AppError::Validation(format!(
                "max lifetime must be 1 to {} seconds",
                MAX_LIFETIME.as_secs()
            )));
        }
        let owner = launch.owner.as_ref().map(Owner::of);
        {
            let entries = self.entries();
            let running: Vec<&Arc<Entry>> = entries.iter().filter(|e| e.running()).collect();
            if running.len() >= MAX_RUNNING {
                return Err(AppError::Conflict(format!(
                    "{MAX_RUNNING} background processes are already running; stop one first"
                )));
            }
            if let Some(name) = &launch.name {
                let same = |e: &&&Arc<Entry>| {
                    e.name.as_ref() == Some(name)
                        && e.owner.as_ref().map(|o| &o.actor) == owner.as_ref().map(|o| &o.actor)
                };
                if let Some(existing) = running.iter().find(same) {
                    return Err(AppError::Conflict(format!(
                        "background process {name} is already running as {}; stop it or pick another name",
                        existing.id
                    )));
                }
            }
        }

        let id = format!("proc_{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
        let mut command = match &launch.fence {
            Some(fence) => crate::seatbelt::fenced_command(Path::new("/bin/sh"), fence),
            None => Command::new("/bin/sh"),
        };
        command
            .env_remove(rushdino_common::config::API_SECRET_ENV)
            .args(["-c", &launch.command])
            .current_dir(&launch.cwd)
            .envs(launch.env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .env(MARKER_ENV, &id)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(false);
        #[cfg(unix)]
        command.process_group(0);
        let mut child = command.spawn().map_err(|error| {
            AppError::Agent(format!("could not start the background process: {error}"))
        })?;
        let started_at = Utc::now();
        let (changed, _) = watch::channel(0);
        let (stop, stops) = mpsc::channel(1);
        let entry = Arc::new(Entry {
            id,
            name: launch.name,
            command: launch.command,
            cwd: launch.cwd,
            fenced: launch.fence.is_some(),
            owner,
            started_at,
            started_instant: StdInstant::now(),
            expires_at: started_at
                + chrono::Duration::from_std(lifetime).unwrap_or(chrono::Duration::MAX),
            pid: child.id(),
            output: Mutex::new(Output::default()),
            status: Mutex::new(Status {
                state: State::Running,
                exit_code: None,
                signal: None,
                stop_reason: None,
                ended_at: None,
            }),
            changed,
            stop,
        });
        let readers = [
            child
                .stdout
                .take()
                .map(|out| tokio::spawn(read_stream(entry.clone(), Stream::Stdout, out))),
            child
                .stderr
                .take()
                .map(|err| tokio::spawn(read_stream(entry.clone(), Stream::Stderr, err))),
        ];
        {
            let mut entries = self.entries();
            entries.push(entry.clone());
            prune_ended(&mut entries);
        }
        self.write_records();
        tokio::spawn(supervise(
            Arc::downgrade(self),
            entry.clone(),
            child,
            stops,
            Instant::now() + lifetime,
            readers,
            launch.caller_token,
        ));
        Ok(entry.view())
    }

    /// The processes `caller` sees, newest first.
    pub fn list(&self, caller: Option<&Caller>) -> Vec<ProcessView> {
        let entries = self.entries();
        entries
            .iter()
            .rev()
            .filter(|entry| visible(caller, entry.owner.as_ref()))
            .map(|entry| entry.view())
            .collect()
    }

    pub fn get(&self, caller: Option<&Caller>, key: &str) -> Result<ProcessView> {
        Ok(self.find(caller, key)?.view())
    }

    /// The process `key` names (its ID, or its name, a running one first) that `caller` sees.
    fn find(&self, caller: Option<&Caller>, key: &str) -> Result<Arc<Entry>> {
        let entries = self.entries();
        let seen: Vec<&Arc<Entry>> = entries
            .iter()
            .filter(|entry| visible(caller, entry.owner.as_ref()))
            .collect();
        seen.iter()
            .find(|entry| entry.id == key)
            .or_else(|| {
                let named = seen
                    .iter()
                    .rev()
                    .filter(|entry| entry.name.as_deref() == Some(key));
                named
                    .clone()
                    .find(|entry| entry.running())
                    .or_else(|| named.clone().next())
            })
            .map(|entry| Arc::clone(entry))
            .ok_or_else(|| AppError::NotFound(format!("no background process {key}")))
    }

    /// Output lines of `key`: the last `tail`, or from `since`, filtered by `grep` and `stream`;
    /// the last 100 when neither is given. With `follow_for_secs`, waits that long for more output
    /// first (or until the process ends), from where the output stood at the call.
    pub async fn logs(
        &self,
        caller: Option<&Caller>,
        key: &str,
        query: LogQuery,
    ) -> Result<LogPage> {
        let entry = self.find(caller, key)?;
        let grep = query.grep.as_deref().map(compile).transpose()?;
        let mut since = query.since;
        if let Some(secs) = query.follow_for_secs {
            let wait = Duration::from_secs(secs).min(MAX_WAIT);
            if since.is_none() && query.tail.is_none() {
                since = Some(entry.output().next_seq());
            }
            let mut changes = entry.changed.subscribe();
            let deadline = Instant::now() + wait;
            while entry.running() {
                if tokio::time::timeout_at(deadline, changes.changed())
                    .await
                    .is_err()
                {
                    break;
                }
            }
        }
        let tail = match (query.tail, since) {
            (None, None) => Some(DEFAULT_TAIL),
            (tail, _) => tail,
        };
        let page = entry.output().select(&Selection {
            tail,
            since,
            grep: grep.as_ref(),
            stream: query.stream,
        });
        Ok(LogPage {
            process: entry.view(),
            page,
        })
    }

    /// Waits until an output line matches `for_output`, or, without it, until the process ends;
    /// gives up when the process ends without a match or the timeout passes.
    pub async fn wait(
        &self,
        caller: Option<&Caller>,
        key: &str,
        query: WaitQuery,
    ) -> Result<WaitOutcome> {
        let entry = self.find(caller, key)?;
        let pattern = query.for_output.as_deref().map(compile).transpose()?;
        let timeout = Duration::from_secs(query.timeout_secs.unwrap_or(60));
        if timeout.is_zero() || timeout > MAX_WAIT {
            return Err(AppError::Validation(format!(
                "timeout must be 1 to {} seconds",
                MAX_WAIT.as_secs()
            )));
        }
        let since = query.since.unwrap_or(0);
        let deadline = Instant::now() + timeout;
        let mut changes = entry.changed.subscribe();
        let outcome = loop {
            changes.borrow_and_update();
            if let Some(pattern) = &pattern {
                if let Some(line) = entry.output().find(since, pattern) {
                    break (WaitResult::Matched, Some(line));
                }
            }
            if !entry.running() {
                break (WaitResult::Exited, None);
            }
            if tokio::time::timeout_at(deadline, changes.changed())
                .await
                .is_err()
            {
                break (WaitResult::TimedOut, None);
            }
        };
        let tail = match outcome.0 {
            WaitResult::Matched => Vec::new(),
            _ => {
                entry
                    .output()
                    .select(&Selection {
                        tail: Some(WAIT_TAIL),
                        ..Selection::default()
                    })
                    .lines
            }
        };
        Ok(WaitOutcome {
            outcome: outcome.0,
            line: outcome.1,
            process: entry.view(),
            tail,
        })
    }

    /// Stops `key`: SIGTERM to its process group, SIGKILL after the grace period.
    pub async fn stop(&self, caller: Option<&Caller>, key: &str) -> Result<ProcessView> {
        let entry = self.find(caller, key)?;
        stop_entry(&entry, reason::STOPPED).await;
        Ok(entry.view())
    }

    /// Stops every running process; returns how many it stopped.
    pub async fn stop_all(&self, why: &'static str) -> usize {
        self.stop_where(why, |_| true).await
    }

    /// Stops the processes started from `conversation` or a run working for it.
    pub async fn stop_conversation(&self, conversation: &str, why: &'static str) -> usize {
        self.stop_where(why, |owner| {
            owner.is_some_and(|owner| {
                owner.conversation.as_deref() == Some(conversation)
                    || owner.root_conversation.as_deref() == Some(conversation)
            })
        })
        .await
    }

    /// Stops the processes started by `run`.
    pub async fn stop_run(&self, run: &str, why: &'static str) -> usize {
        self.stop_where(why, |owner| {
            owner.is_some_and(|owner| owner.caller_run.as_deref() == Some(run))
        })
        .await
    }

    pub async fn shutdown(&self) {
        let stopped = self.stop_all(reason::SHUTDOWN).await;
        if stopped > 0 {
            tracing::info!(stopped, "stopped background processes at shutdown");
        }
    }

    async fn stop_where(
        &self,
        why: &'static str,
        matches: impl Fn(Option<&Owner>) -> bool,
    ) -> usize {
        let targets: Vec<Arc<Entry>> = self
            .entries()
            .iter()
            .filter(|entry| entry.running() && matches(entry.owner.as_ref()))
            .cloned()
            .collect();
        futures::future::join_all(targets.iter().map(|entry| stop_entry(entry, why))).await;
        targets.len()
    }

    fn write_records(&self) {
        let records: Vec<Record> = self
            .entries()
            .iter()
            .filter(|entry| entry.running())
            .filter_map(|entry| {
                Some(Record {
                    id: entry.id.clone(),
                    pgid: entry.pgid()?,
                    started: entry.started_at.timestamp(),
                })
            })
            .collect();
        let path = self.root.join(RECORDS);
        let written = if records.is_empty() {
            match std::fs::remove_file(&path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            }
        } else {
            std::fs::create_dir_all(&self.root).and_then(|()| {
                std::fs::write(&path, serde_json::to_vec(&records).unwrap_or_default())
            })
        };
        if let Err(error) = written {
            tracing::warn!(%error, "could not record running background processes");
        }
    }
}

/// Asks the supervisor to stop `entry` and waits until it has.
async fn stop_entry(entry: &Entry, why: &'static str) {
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

async fn supervise(
    registry: Weak<BackgroundProcesses>,
    entry: Arc<Entry>,
    mut child: Child,
    mut stops: mpsc::Receiver<&'static str>,
    deadline: Instant,
    readers: [Option<tokio::task::JoinHandle<()>>; 2],
    caller_token: Option<crate::caller_tokens::CallerToken>,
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
    // Whatever the shell left behind in its group goes with it, and so does its caller token.
    kill_group(pgid, Signal::Kill);
    drop(caller_token);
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

async fn read_stream<R: AsyncRead + Unpin>(entry: Arc<Entry>, stream: Stream, mut reader: R) {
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
fn prune_ended(entries: &mut Vec<Arc<Entry>>) {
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

/// An agent sees the processes it started and those of the Project it works in (an agent in a
/// Project only that Project's); the operator sees all.
fn visible(caller: Option<&Caller>, owner: Option<&Owner>) -> bool {
    let Some(caller) = caller else {
        return true;
    };
    let Some(owner) = owner else {
        return false;
    };
    let own =
        owner.actor == caller.actor && crate::caller::sees(Some(caller), owner.project.as_deref());
    let project = caller.project.is_some() && owner.project == caller.project;
    own || project
}

fn validate_name(name: &str) -> Result<()> {
    let valid = !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if valid && !name.starts_with("proc_") {
        return Ok(());
    }
    Err(AppError::Validation(
        "name must be 1 to 64 letters, digits, '.', '_' or '-', not starting with proc_".into(),
    ))
}

fn compile(pattern: &str) -> Result<Regex> {
    regex::RegexBuilder::new(pattern)
        .size_limit(1 << 20)
        .build()
        .map_err(|error| AppError::Validation(format!("invalid pattern {pattern:?}: {error}")))
}

/// Stops the process groups a server that did not shut down cleanly left in `root`'s records,
/// each only when its leader is still the process that was started then.
fn reap(root: &Path) {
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

/// The shell command `rushdino process start -- <words…>` runs: one word as it is, several
/// quoted so the shell sees the same words.
pub fn command_from_words(words: &[String]) -> String {
    match words {
        [one] => one.clone(),
        words => words
            .iter()
            .map(|word| shell_quote(word))
            .collect::<Vec<_>>()
            .join(" "),
    }
}

fn shell_quote(word: &str) -> String {
    let plain = !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./:=@%+,".contains(c));
    if plain {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

/// Why `bash` should not run `command`: it backgrounds a process (a trailing `&`, `nohup`,
/// `disown`, `setsid`) that the call's process group would kill or that would escape every
/// stop; such a process belongs in `rushdino process start`.
pub fn backgrounding_hint(command: &str) -> Option<String> {
    let trimmed = command.trim_end();
    let trailing_ampersand = trimmed.ends_with('&') && !trimmed.ends_with("&&") && {
        let before = trimmed[..trimmed.len() - 1].trim_end();
        !before.ends_with(['>', '<', '|'])
    };
    let detaches = unquoted_words(command)
        .iter()
        .any(|word| matches!(word.as_str(), "nohup" | "disown" | "setsid"));
    if !trailing_ampersand && !detaches {
        return None;
    }
    Some(
        "This command backgrounds a process, which bash cannot keep: it is killed when the call \
         ends, or escapes every stop. Start long-running commands (dev servers, watchers, long \
         test runs) with `rushdino process start --name <name> -- <command>`, then use \
         `rushdino process wait <name> --for-output <regex>`, `rushdino process logs <name>` and \
         `rushdino process stop <name>`."
            .to_owned(),
    )
}

/// The words of `command` outside quotes, split at blanks and shell operators.
fn unquoted_words(command: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quote: Option<char> = None;
    for c in command.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(c),
            (None, c) if c.is_whitespace() || ";&|()`".contains(c) => {
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
            }
            (None, c) => word.push(c),
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

#[cfg(test)]
#[path = "background_processes_tests.rs"]
mod tests;
