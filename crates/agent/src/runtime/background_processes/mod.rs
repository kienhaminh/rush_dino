//! Background processes (ADR 0060): long-running shell commands, such as dev servers, watchers
//! and long test runs, that an agent starts and keeps working past. The server holds them, so
//! they outlive the `bash` call that started them; the caller reads their output, waits for a
//! line, and stops them. Admission (risk check, fence, workspace) is
//! `AgentEngine::start_background_process`; this registry runs, observes and stops them.

mod helpers;
mod supervisor;
mod types;

use std::{
    path::PathBuf,
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};

use chrono::Utc;
use rushdino_common::{AppError, Result};
use tokio::{
    sync::{mpsc, watch},
    time::Instant,
};

#[cfg(test)]
use crate::background_process_output::LINE_MAX_BYTES;
pub use crate::background_process_output::{Line, Page, Stream};
use crate::{
    background_process_output::{Output, Selection},
    caller::Caller,
    tracing::{SpanKind, SpanRecord, SpanStatus},
};

pub use helpers::{backgrounding_hint, command_from_words};
pub use types::{
    reason, Launch, LogPage, LogQuery, Owner, ProcessEnded, ProcessView, State, WaitOutcome,
    WaitQuery, WaitResult,
};
use types::{Entry, ProcessLog, ProcessTrace, Record, Status};

/// Ensures any background processes started by a delegated run (peer inbox turn or subagent)
/// are stopped on explicit [`Self::finish`] or unexpected drop.
pub(crate) struct DelegationProcessGuard {
    processes: Option<Arc<BackgroundProcesses>>,
    run_id: String,
    cleaned: bool,
}

impl DelegationProcessGuard {
    pub(crate) fn new(processes: Option<Arc<BackgroundProcesses>>, run_id: String) -> Self {
        Self {
            processes,
            run_id,
            cleaned: false,
        }
    }

    pub(crate) async fn finish(&mut self) {
        if self.cleaned {
            return;
        }
        self.cleaned = true;
        if let Some(processes) = self.processes.take() {
            processes
                .stop_run(&self.run_id, reason::DELEGATION_ENDED)
                .await;
        }
    }
}

impl Drop for DelegationProcessGuard {
    fn drop(&mut self) {
        if self.cleaned {
            return;
        }
        self.cleaned = true;
        if let Some(processes) = self.processes.take() {
            let run_id = std::mem::take(&mut self.run_id);
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    processes.stop_run(&run_id, reason::DELEGATION_ENDED).await;
                });
            }
        }
    }
}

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
pub(super) const ENDED_KEPT: usize = 50;
/// A partial line with no newline after this long is kept as a line.
pub(super) const PARTIAL_FLUSH: Duration = Duration::from_millis(200);
/// Lines a read with neither `tail` nor `since` returns.
const DEFAULT_TAIL: usize = 100;
/// Lines a failed wait returns, to show why.
const WAIT_TAIL: usize = 20;
/// The running processes' groups, so a server that crashed has its leftovers stopped on restart.
pub(super) const RECORDS: &str = "running.json";
/// Set in every background process's environment to its ID.
pub const MARKER_ENV: &str = "RUSHDINO_BACKGROUND_PROCESS";
/// Ended-process events buffered for slow subscribers.
const ENDED_CAPACITY: usize = 64;

/// The server's background processes, in memory: they die with the server, which stops them at
/// shutdown and stops a crashed server's leftovers when it starts again.
pub struct BackgroundProcesses {
    root: PathBuf,
    entries: Mutex<Vec<Arc<Entry>>>,
    start_lock: Mutex<()>,
    records_lock: Mutex<()>,
    ended: tokio::sync::broadcast::Sender<ProcessEnded>,
    pool: Option<sqlx::SqlitePool>,
    boot_id: String,
}

impl BackgroundProcesses {
    /// A registry keeping its records under `root`; stops the process groups a previous server
    /// left running there.
    pub fn new(root: PathBuf) -> Arc<Self> {
        Self::with_optional_pool(root, None)
    }

    pub fn with_pool(root: PathBuf, pool: sqlx::SqlitePool) -> Arc<Self> {
        Self::with_optional_pool(root, Some(pool))
    }

    fn with_optional_pool(root: PathBuf, pool: Option<sqlx::SqlitePool>) -> Arc<Self> {
        supervisor::reap(&root);
        Arc::new(Self {
            root,
            pool,
            boot_id: uuid::Uuid::new_v4().to_string(),
            entries: Mutex::new(Vec::new()),
            start_lock: Mutex::new(()),
            records_lock: Mutex::new(()),
            ended: tokio::sync::broadcast::channel(ENDED_CAPACITY).0,
        })
    }

    /// Save indeterminate outcomes recovered from the previous server's process journal.
    pub async fn reconcile_lost(&self) -> rushdino_common::Result<()> {
        let Some(pool) = &self.pool else {
            return Ok(());
        };
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        let rows: Vec<(String, String, bool)> = sqlx::query_as(
            "SELECT process_id, event_json, suppress_wake FROM process_launches WHERE boot_id <> ?1",
        )
        .bind(&self.boot_id)
        .fetch_all(&mut *tx)
        .await?;
        for (id, json, suppress_wake) in rows {
            let event: ProcessEnded =
                serde_json::from_str(&json).map_err(|e| AppError::Agent(e.to_string()))?;
            if !suppress_wake && crate::process_wake::should_wake(&event.process) {
                sqlx::query("INSERT OR IGNORE INTO process_wakes(process_id,event_json,created_at) VALUES (?1,?2,?3)")
                    .bind(&id).bind(json).bind(Utc::now().to_rfc3339()).execute(&mut *tx).await?;
            }
            sqlx::query("DELETE FROM process_launches WHERE process_id=?1")
                .bind(&id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Every process that ends from now on, once each, with its last output lines.
    pub fn subscribe_ended(&self) -> tokio::sync::broadcast::Receiver<ProcessEnded> {
        self.ended.subscribe()
    }

    pub(super) fn announce_ended(&self, ended: ProcessEnded) {
        let _ = self.ended.send(ended);
    }

    /// Whether a read (get, logs, wait) has already shown process `id`'s end to its owner.
    pub fn end_seen(&self, id: &str) -> bool {
        self.entries().iter().any(|entry| {
            entry.id == id && entry.end_seen.load(std::sync::atomic::Ordering::Acquire)
        })
    }

    fn entries(&self) -> std::sync::MutexGuard<'_, Vec<Arc<Entry>>> {
        self.entries.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn has_running(&self) -> bool {
        self.entries().iter().any(|entry| entry.running())
    }

    /// Bot IDs that currently own a running background process or script.
    pub fn running_bot_ids(&self) -> std::collections::HashSet<String> {
        self.entries()
            .iter()
            .filter(|entry| entry.running())
            .filter_map(|entry| entry.owner.as_ref().map(|owner| owner.actor.clone()))
            .collect()
    }

    /// Record the intent before starting the command, so a server loss is reported honestly.
    pub async fn start_durable(self: &Arc<Self>, launch: Launch) -> Result<ProcessView> {
        let Some(pool) = &self.pool else {
            return self.start(launch);
        };
        let id = format!("proc_{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
        let now = Utc::now();
        let view = ProcessView {
            id: id.clone(),
            name: launch.name.clone(),
            command: launch.command.clone(),
            cwd: launch.cwd.display().to_string(),
            state: State::Exited,
            exit_code: None,
            signal: None,
            stop_reason: None,
            pid: None,
            started_at: now,
            ended_at: None,
            expires_at: now
                .checked_add_signed(
                    chrono::Duration::from_std(launch.lifetime.unwrap_or(DEFAULT_LIFETIME))
                        .unwrap_or(chrono::Duration::MAX),
                )
                .unwrap_or(now),
            owner: launch.owner.as_ref().map(Owner::of),
            cursor: 0,
        };
        let event = ProcessEnded {
            process: view,
            tail: Vec::new(),
            outcome_unknown: true,
        };
        let json = serde_json::to_string(&event).map_err(|e| AppError::Agent(e.to_string()))?;
        sqlx::query(
            "INSERT INTO process_launches(process_id, boot_id, event_json) VALUES (?1, ?2, ?3)",
        )
        .bind(&id)
        .bind(&self.boot_id)
        .bind(json)
        .execute(pool)
        .await?;
        let result = self.start_with_id(launch, id.clone());
        if result.is_err() {
            sqlx::query("DELETE FROM process_launches WHERE process_id=?1")
                .bind(&id)
                .execute(pool)
                .await?;
        }
        result
    }

    /// Starts `launch` in its own process group, with stdout and stderr kept as numbered lines.
    pub fn start(self: &Arc<Self>, launch: Launch) -> Result<ProcessView> {
        let id = format!("proc_{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
        self.start_with_id(launch, id)
    }

    fn start_with_id(self: &Arc<Self>, launch: Launch, id: String) -> Result<ProcessView> {
        if launch.command.trim().is_empty() {
            return Err(AppError::Validation("command is required".into()));
        }
        if let Some(name) = &launch.name {
            helpers::validate_name(name)?;
        }
        let lifetime = launch.lifetime.unwrap_or(DEFAULT_LIFETIME);
        if lifetime.is_zero() || lifetime > MAX_LIFETIME {
            return Err(AppError::Validation(format!(
                "max lifetime must be 1 to {} seconds",
                MAX_LIFETIME.as_secs()
            )));
        }
        if let Some(idle) = launch.idle_timeout {
            if idle.is_zero() || idle > MAX_LIFETIME {
                return Err(AppError::Validation(format!(
                    "idle timeout must be 1 to {} seconds",
                    MAX_LIFETIME.as_secs()
                )));
            }
        }
        let owner = launch.owner.as_ref().map(Owner::of);
        let _start_guard = self.start_lock.lock().unwrap_or_else(|e| e.into_inner());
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

        let workspace = launch
            .owner
            .as_ref()
            .filter(|owner| owner.workspace_fenced)
            .map(|owner| {
                owner
                    .workspace
                    .as_deref()
                    .map(std::path::Path::new)
                    .ok_or_else(|| AppError::Validation("Missing pinned Space folder".into()))
            })
            .transpose()?;
        let mut command =
            crate::shell_runner::guarded_shell(&launch.command, launch.guard.as_ref(), workspace)?;
        // A bot's process (one with an owner) gets the bot's environment, as its `bash` does.
        crate::shell_runner::set_env(&mut command, &launch.env, launch.owner.is_some());
        command
            .current_dir(&launch.cwd)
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
        let started_instant = Instant::now();
        let (changed, _) = watch::channel(0);
        let (stop, stops) = mpsc::channel(1);
        let log_file = std::fs::create_dir_all(&self.root)
            .and_then(|()| ProcessLog::create(self.root.join(format!("{id}.log"))))
            .map_err(|error| {
                tracing::warn!(%error, id = %id, "could not create background process log file");
            })
            .ok();
        let trace = launch.tracer.map(|tracer| {
            let span_id = uuid::Uuid::new_v4().to_string();
            let (trace_id, parent_span_id) =
                match launch.owner.as_ref().and_then(Caller::trace_parent) {
                    Some((trace, span)) => (trace.to_owned(), Some(span.to_owned())),
                    None => (uuid::Uuid::new_v4().to_string(), None),
                };
            tracer.record(SpanRecord {
                span_id: span_id.clone(),
                trace_id,
                parent_span_id,
                kind: SpanKind::Process,
                name: launch
                    .name
                    .clone()
                    .unwrap_or_else(|| format!("process:{id}")),
                status: SpanStatus::Running,
                conversation_id: launch.owner.as_ref().and_then(|c| c.conversation.clone()),
                agent_id: launch.owner.as_ref().map(|c| c.actor.clone()),
                epoch_id: None,
                failure_class: None,
                attributes_json: Some(
                    serde_json::json!({
                        "processId": id,
                        "command": launch.command,
                        "cwd": launch.cwd.display().to_string(),
                        "pid": child.id(),
                    })
                    .to_string(),
                ),
                retention_pin: false,
                provider: None,
                model: None,
                auth_method: None,
                prompt_tokens: None,
                completion_tokens: None,
                cache_read_tokens: None,
                cache_write_tokens: None,
                cost_micro_usd: None,
                duration_ms: None,
                input_excerpt: Some(launch.command.clone()),
                output_excerpt: None,
                started_at: started_at.to_rfc3339(),
                ended_at: None,
            });
            ProcessTrace {
                tracer,
                span_id,
                started: started_instant,
            }
        });
        let entry = Arc::new(Entry {
            id,
            name: launch.name,
            command: launch.command,
            cwd: launch.cwd,
            owner,
            started_at,
            expires_at: started_at
                + chrono::Duration::from_std(lifetime).unwrap_or(chrono::Duration::MAX),
            idle_timeout: launch.idle_timeout,
            last_activity: Mutex::new(started_instant),
            activity_notify: Arc::new(tokio::sync::Notify::new()),
            pid: child.id(),
            output: Mutex::new(Output::default()),
            log_file: Mutex::new(log_file),
            trace,
            status: Mutex::new(Status {
                state: State::Running,
                exit_code: None,
                signal: None,
                stop_reason: None,
                ended_at: None,
            }),
            changed,
            stop,
            end_seen: std::sync::atomic::AtomicBool::new(false),
        });
        let readers = [
            child.stdout.take().map(|out| {
                tokio::spawn(supervisor::read_stream(entry.clone(), Stream::Stdout, out))
            }),
            child.stderr.take().map(|err| {
                tokio::spawn(supervisor::read_stream(entry.clone(), Stream::Stderr, err))
            }),
        ];
        {
            let mut entries = self.entries();
            entries.push(entry.clone());
            supervisor::prune_ended(&mut entries);
        }
        let fenced_mission = launch
            .owner
            .as_ref()
            .filter(|owner| owner.workspace_fenced)
            .and_then(|owner| owner.mission_id.clone());
        drop(_start_guard);
        self.write_records();
        tokio::spawn(supervisor::supervise(
            Arc::downgrade(self),
            entry.clone(),
            child,
            stops,
            Instant::now() + lifetime,
            readers,
        ));
        if let Some(mission_id) = fenced_mission {
            let watched = entry.clone();
            tokio::spawn(async move {
                let mut changes = watched.changed.subscribe();
                loop {
                    if !watched.running() {
                        break;
                    }
                    if crate::space_binding::ensure_live(Some(&mission_id)).is_err() {
                        supervisor::stop_entry(&watched, reason::STOPPED).await;
                        break;
                    }
                    tokio::select! {
                        () = tokio::time::sleep(Duration::from_millis(250)) => {}
                        _ = changes.changed() => {}
                    }
                }
            });
        }
        Ok(entry.view())
    }

    /// The processes `caller` sees, newest first.
    pub fn list(&self, caller: Option<&Caller>) -> Vec<ProcessView> {
        let entries = self.entries();
        entries
            .iter()
            .rev()
            .filter(|entry| helpers::visible(caller, entry.owner.as_ref()))
            .map(|entry| entry.view())
            .collect()
    }

    pub fn get(&self, caller: Option<&Caller>, key: &str) -> Result<ProcessView> {
        let entry = self.find(caller, key)?;
        let view = entry.view();
        entry.note_read();
        Ok(view)
    }

    /// Return a status only after durably recording that an ended result was observed.
    pub async fn get_observed(&self, caller: Option<&Caller>, key: &str) -> Result<ProcessView> {
        let entry = self.find(caller, key)?;
        let view = entry.view();
        self.record_observation(&entry, &view).await?;
        Ok(view)
    }

    async fn record_observation(&self, entry: &Entry, view: &ProcessView) -> Result<()> {
        if view.state == State::Running {
            return Ok(());
        }
        if let Some(pool) = &self.pool {
            if crate::process_wake::should_wake(view) {
                let event = ProcessEnded {
                    process: view.clone(),
                    tail: Vec::new(),
                    outcome_unknown: false,
                };
                let json = serde_json::to_string(&event)
                    .map_err(|error| AppError::Agent(error.to_string()))?;
                sqlx::query("INSERT INTO process_wakes (process_id, event_json, state, created_at) VALUES (?1, ?2, 'observed', ?3) ON CONFLICT(process_id) DO UPDATE SET state='observed' WHERE state='pending'")
                    .bind(&view.id).bind(json).bind(Utc::now().to_rfc3339()).execute(pool).await?;
            }
        }
        entry.note_read();
        Ok(())
    }

    /// The process `key` names (its ID, or its name, a running one first) that `caller` sees.
    fn find(&self, caller: Option<&Caller>, key: &str) -> Result<Arc<Entry>> {
        let entries = self.entries();
        let seen: Vec<&Arc<Entry>> = entries
            .iter()
            .filter(|entry| helpers::visible(caller, entry.owner.as_ref()))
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
        let grep = query.grep.as_deref().map(helpers::compile).transpose()?;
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
        let process = entry.view();
        self.record_observation(&entry, &process).await?;
        Ok(LogPage { process, page })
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
        let pattern = query
            .for_output
            .as_deref()
            .map(helpers::compile)
            .transpose()?;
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
        let process = entry.view();
        self.record_observation(&entry, &process).await?;
        Ok(WaitOutcome {
            outcome: outcome.0,
            line: outcome.1,
            process,
            tail,
        })
    }

    /// Stops `key`: SIGTERM to its process group, SIGKILL after the grace period.
    pub async fn stop(&self, caller: Option<&Caller>, key: &str) -> Result<ProcessView> {
        let entry = self.find(caller, key)?;
        let recorded = self.record_stop(&entry.id).await;
        supervisor::stop_entry(&entry, reason::STOPPED).await;
        recorded?;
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

    pub(super) async fn record_stop(&self, id: &str) -> Result<()> {
        if let Some(pool) = &self.pool {
            sqlx::query("UPDATE process_launches SET suppress_wake=1 WHERE process_id=?1")
                .bind(id)
                .execute(pool)
                .await?;
        }
        Ok(())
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
        for entry in &targets {
            if let Err(error) = self.record_stop(&entry.id).await {
                tracing::error!(process = %entry.id, %error, "could not record intentional stop");
            }
        }
        futures::future::join_all(
            targets
                .iter()
                .map(|entry| supervisor::stop_entry(entry, why)),
        )
        .await;
        targets.len()
    }

    pub(super) fn write_records(&self) {
        let _records_guard = self.records_lock.lock().unwrap_or_else(|e| e.into_inner());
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
            std::fs::create_dir_all(&self.root)
                .and_then(|()| rushdino_common::fs_atomic::write_json_atomic(&path, &records))
        };
        if let Err(error) = written {
            tracing::warn!(%error, "could not record running background processes");
        }
    }
}

#[cfg(test)]
#[path = "background_processes_tests.rs"]
mod tests;
