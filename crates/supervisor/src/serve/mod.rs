//! One Supervisor per command task: authenticated control socket, durable
//! prepare/launch records around every spawn, per-execution Seatbelt
//! domains that are observed and stopped by label, output drained into
//! domain-private files by a helper that outlives the Supervisor, sequenced
//! stdin for session executions, adoption of domains a previous Supervisor
//! left running, and server-loss detection.
mod input;
mod launch;
mod monitor;
mod recover;
mod stop;

use std::{
    collections::HashMap,
    fs::{self, OpenOptions},
    os::{
        fd::{AsRawFd, OwnedFd},
        unix::{
            fs::{OpenOptionsExt, PermissionsExt},
            net::{UnixListener, UnixStream},
        },
    },
    path::PathBuf,
    process::Child,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc, Mutex, MutexGuard,
    },
    thread,
    time::{Duration, Instant},
};

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::{
    channel::recv_fd,
    journal::{now_ms, Journal},
    label::Label,
    protocol::{open, recv, seal, send, PROTOCOL},
};

pub struct Options {
    pub home: PathBuf,
    pub task: String,
    pub idle: Duration,
    /// The confinement this helper provides, named in every hello.
    pub backend: &'static str,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Running,
    Stopping,
    Exited,
    Stopped,
    LaunchFailed,
    /// Ended while no Supervisor observed it; its outcome is unknown.
    Lost,
}

impl Phase {
    fn label(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Stopping => "stopping",
            Self::Exited => "exited",
            Self::Stopped => "stopped",
            Self::LaunchFailed => "launch_failed",
            Self::Lost => "lost",
        }
    }

    fn active(self) -> bool {
        matches!(self, Self::Running | Self::Stopping)
    }
}

/// A domain's output files, written by its drainer.
struct Output {
    dir: PathBuf,
}

impl Output {
    fn bytes(&self, name: &str) -> u64 {
        fs::metadata(self.dir.join(name)).map_or(0, |m| m.len())
    }

    fn truncated(&self) -> bool {
        self.dir.join("truncated").exists()
    }

    fn drained(&self) -> bool {
        self.dir.join("drained").exists()
    }
}

/// A session's stdin: inputs are applied in sequence order, once each,
/// through a writer thread so a full pipe never holds the state lock.
struct Session {
    queue: Option<mpsc::Sender<Vec<u8>>>,
    pending: Arc<AtomicU64>,
    digests: Vec<String>,
    bytes: u64,
    closed: bool,
}

impl Session {
    fn close(&mut self) {
        self.closed = true;
        self.queue = None;
    }

    fn status(&self) -> Value {
        json!({
            "nextSeq": self.digests.len() + 1,
            "bytes": self.bytes,
            "closed": self.closed,
            "pendingBytes": self.pending.load(Ordering::SeqCst),
        })
    }
}

struct Execution {
    digest: String,
    phase: Phase,
    receipt: Value,
    launch: Value,
    root_exit: Option<Value>,
    stop_reason: Option<String>,
    cleanup: Option<String>,
    stop: Value,
    deadline_ms: Option<u64>,
    output: Output,
    child: Option<Child>,
    label: Arc<Label>,
    session: Option<Session>,
    /// When members were first seen gone while output was still draining.
    idle_since: Option<Instant>,
    /// A long-lived service launch: no deadline, output past the bound is discarded.
    service: bool,
}

impl Execution {
    fn status(&self) -> Value {
        let mut receipt = self.receipt.clone();
        receipt["phase"] = json!(self.phase.label());
        receipt["launch"] = self.launch.clone();
        json!({
            "receipt": receipt,
            "rootExit": self.root_exit,
            "stopReason": self.stop_reason,
            "cleanup": self.cleanup,
            "stop": self.stop,
            "session": self.session.as_ref().map(Session::status),
            "stdoutBytes": self.output.bytes("stdout"),
            "stderrBytes": self.output.bytes("stderr"),
            "truncated": self.output.truncated(),
        })
    }

    /// Settles a domain that ended while no Supervisor observed it.
    fn lose(&mut self, ended: &str) -> Value {
        self.phase = Phase::Lost;
        self.cleanup = Some("confirmed_stopped".into());
        self.stop = json!({"stop": "confirmed_stopped", "ended": ended, "membersLeft": 0});
        if let Some(session) = self.session.as_mut() {
            session.close();
        }
        self.stop.clone()
    }
}

struct State {
    server_gen: i64,
    blocked: Option<String>,
    journal: Journal,
    journal_since_ms: Option<u64>,
    /// Why the journal cannot be trusted as a complete record, if it cannot.
    journal_fault: Option<String>,
    executions: HashMap<String, Execution>,
    last_activity: Instant,
    last_contact_ms: u64,
    server_absent: bool,
}

struct Supervisor {
    options: Options,
    key: Vec<u8>,
    boot: String,
    helper_sha256: String,
    exe: PathBuf,
    state: Mutex<State>,
}

#[cfg(target_os = "macos")]
fn boot_id() -> String {
    let mut buf = [0u8; 128];
    let mut len = buf.len();
    // SAFETY: the name is a valid C string and the buffer length is passed.
    let rc = unsafe {
        libc::sysctlbyname(
            c"kern.bootsessionuuid".as_ptr(),
            buf.as_mut_ptr().cast(),
            &raw mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return String::new();
    }
    String::from_utf8_lossy(&buf[..len])
        .trim_end_matches('\0')
        .to_owned()
}

#[cfg(target_os = "linux")]
fn boot_id() -> String {
    fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .map(|id| id.trim().to_owned())
        .unwrap_or_default()
}

fn obj(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap_or_default()
}

pub fn run(options: Options) -> i32 {
    // SAFETY: ignoring SIGPIPE/SIGXFSZ keeps write errors as errors.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
        libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
    }
    let Ok(key) = fs::read(options.home.join("supervisor.key")) else {
        eprintln!("rushdino-supervisor: supervisor.key is unreadable");
        return 2;
    };
    let Ok(lock) = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(options.home.join("supervisor.lock"))
    else {
        return 2;
    };
    // SAFETY: flock on an owned descriptor.
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        eprintln!("rushdino-supervisor: another Supervisor serves this home");
        return 3;
    }
    let Ok(exe) = std::env::current_exe().and_then(|p| p.canonicalize()) else {
        return 2;
    };
    let helper_sha256 = fs::read(&exe)
        .map(|bytes| hex::encode(Sha256::digest(bytes)))
        .unwrap_or_default();
    let loaded = Journal::load(options.home.join("journal.jsonl"), key.clone());
    let supervisor = Arc::new(Supervisor {
        key,
        boot: boot_id(),
        helper_sha256,
        exe,
        state: Mutex::new(State {
            server_gen: 0,
            blocked: loaded.fault.clone(),
            journal: loaded.journal,
            journal_since_ms: loaded.records.first().and_then(|r| r["atMs"].as_u64()),
            journal_fault: loaded.fault.clone(),
            executions: HashMap::new(),
            last_activity: Instant::now(),
            last_contact_ms: now_ms(),
            server_absent: false,
        }),
        options,
    });
    supervisor.recover(&loaded.records, loaded.fault.as_deref());
    let socket = supervisor.options.home.join("c");
    let _ = fs::remove_file(&socket);
    let Ok(listener) = UnixListener::bind(&socket) else {
        eprintln!("rushdino-supervisor: cannot bind the control socket");
        return 2;
    };
    let _ = fs::set_permissions(&socket, fs::Permissions::from_mode(0o600));
    let monitor = supervisor.clone();
    thread::spawn(move || monitor.monitor());
    for connection in listener.incoming().flatten() {
        let supervisor = supervisor.clone();
        thread::spawn(move || supervisor.serve(connection));
    }
    0
}

impl Supervisor {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn record(self: &Arc<Self>, state: &mut State, kind: &str, fields: Value) -> bool {
        match state.journal.append(kind, obj(fields)) {
            Ok(_) => true,
            Err(error) => {
                state
                    .journal_fault
                    .get_or_insert_with(|| format!("journal: {error}"));
                if state.blocked.is_none() {
                    state.blocked = Some(format!("journal: {error}"));
                    let ids: Vec<String> = state.executions.keys().cloned().collect();
                    for id in ids {
                        self.begin_stop(state, &id, "journal_failure", false);
                    }
                }
                false
            }
        }
    }

    fn receipt(&self, id: &str, domain: &str, prepare: &Value) -> Value {
        json!({
            "execution": id,
            "domain": domain,
            "boot": self.boot,
            "policySha256": prepare["policySha256"],
            "grantSha256": prepare["grantSha256"],
            "helperSha256": self.helper_sha256,
            "protocol": PROTOCOL,
        })
    }

    fn serve(self: &Arc<Self>, mut connection: UnixStream) {
        let _ = connection.set_read_timeout(Some(Duration::from_secs(5)));
        let _ = connection.set_write_timeout(Some(Duration::from_secs(5)));
        let Ok(frame) = recv(&mut connection) else {
            return;
        };
        let reply = match open(&self.key, &frame) {
            Some(message) => {
                let channel = if message["type"] == "start" && message["channel"] == true {
                    match recv_fd(&connection) {
                        Ok(Some(fd)) => Some(fd),
                        _ => return,
                    }
                } else {
                    None
                };
                self.dispatch(&message, channel)
            }
            None => json!({"error": "unauthenticated"}),
        };
        let _ = send(&mut connection, &seal(&self.key, reply));
    }

    fn dispatch(self: &Arc<Self>, message: &Value, channel: Option<OwnedFd>) -> Value {
        if message["task"].as_str() != Some(self.options.task.as_str()) {
            return json!({"error": "cross-task"});
        }
        let Some(generation) = message["server_gen"].as_i64() else {
            return json!({"error": "stale-generation"});
        };
        let mut state = self.lock();
        state.last_activity = Instant::now();
        if message["type"] == "hello" {
            if generation < state.server_gen || generation <= 0 {
                return json!({"error": "stale-generation"});
            }
            state.server_gen = generation;
            self.contact(&mut state, generation);
            return json!({
                "protocol": PROTOCOL,
                "backend": self.options.backend,
                "boot": self.boot,
                "helper_sha256": self.helper_sha256,
                "pid": std::process::id(),
                "blocked": state.blocked,
                "journal": {"sinceMs": state.journal_since_ms, "fault": state.journal_fault},
            });
        }
        if generation != state.server_gen {
            return json!({"error": "stale-generation"});
        }
        self.contact(&mut state, generation);
        match message["type"].as_str() {
            Some("start") => self.start(&mut state, message, channel),
            Some("status") => {
                let id = message["execution"].as_str().unwrap_or_default();
                state
                    .executions
                    .get(id)
                    .map_or_else(|| json!({"error": "unknown-execution"}), Execution::status)
            }
            Some("input") => self.input(&mut state, message),
            Some("stop") => {
                let id = message["execution"].as_str().unwrap_or_default().to_owned();
                if !state.executions.contains_key(&id) {
                    return json!({"error": "unknown-execution"});
                }
                let reason = message["reason"].as_str().unwrap_or("stopped").to_owned();
                let started = self.begin_stop(&mut state, &id, &reason, false);
                json!({"started": started})
            }
            _ => json!({"error": "unknown-type"}),
        }
    }

    /// An authenticated message from the current server generation; the
    /// first after an absence is journaled.
    fn contact(self: &Arc<Self>, state: &mut State, generation: i64) {
        let absent_ms = now_ms().saturating_sub(state.last_contact_ms);
        state.last_contact_ms = now_ms();
        if state.server_absent {
            state.server_absent = false;
            self.record(
                state,
                "server_present",
                json!({"serverGen": generation, "absentMs": absent_ms}),
            );
        }
    }
}
