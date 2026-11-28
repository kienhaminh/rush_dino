use std::{path::PathBuf, sync::Mutex, time::Duration};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, watch};

use crate::{
    background_process_output::{Line, Output, Page, Stream},
    caller::Caller,
    seatbelt::Fence,
};

/// Why a process was stopped.
pub mod reason {
    pub const STOPPED: &str = "stopped";
    pub const LIFETIME: &str = "lifetime";
    pub const RESET: &str = "conversation_reset";
    pub const SHUTDOWN: &str = "server_shutdown";
    pub const SIGNAL: &str = "signal";
    pub const DELEGATION_ENDED: &str = "delegation_ended";
    pub const MISSION_RETIRED: &str = "mission_retired";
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
    pub(super) caller_run: Option<String>,
    /// The Build Session mission the caller worked for, if any.
    #[serde(skip)]
    pub(super) mission: Option<String>,
}

impl Owner {
    pub(super) fn of(caller: &Caller) -> Self {
        Self {
            actor: caller.actor.clone(),
            conversation: caller.conversation.clone(),
            root_conversation: caller.root_conversation.clone(),
            run: caller.root_run.clone().or_else(|| caller.run.clone()),
            caller_run: caller.run.clone(),
            mission: caller.mission_id.clone(),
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
pub(super) struct Status {
    pub state: State,
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    pub stop_reason: Option<String>,
    pub ended_at: Option<DateTime<Utc>>,
}

pub(super) struct Entry {
    pub id: String,
    pub name: Option<String>,
    pub command: String,
    pub cwd: PathBuf,
    pub fenced: bool,
    pub owner: Option<Owner>,
    pub started_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub pid: Option<u32>,
    pub output: Mutex<Output>,
    pub status: Mutex<Status>,
    /// Bumped on every output line and state change.
    pub changed: watch::Sender<u64>,
    pub stop: mpsc::Sender<&'static str>,
}

impl Entry {
    pub(super) fn status(&self) -> Status {
        self.status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub(super) fn running(&self) -> bool {
        self.status().state == State::Running
    }

    pub(super) fn view(&self) -> ProcessView {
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

    pub(super) fn output(&self) -> std::sync::MutexGuard<'_, Output> {
        self.output.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn push(&self, stream: Stream, bytes: &[u8]) {
        let text = String::from_utf8_lossy(bytes);
        self.output().push(stream, &text);
        self.changed.send_modify(|version| *version += 1);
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
