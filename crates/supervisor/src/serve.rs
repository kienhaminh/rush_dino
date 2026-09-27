//! One Supervisor per command task: authenticated control socket, durable
//! prepare/launch records around every spawn, per-execution Seatbelt
//! domains that are observed and stopped by label, output drained into
//! domain-private files by a helper that outlives the Supervisor, sequenced
//! stdin for session executions, adoption of domains a previous Supervisor
//! left running, and server-loss detection.
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::{
            fs::{OpenOptionsExt, PermissionsExt},
            net::{UnixListener, UnixStream},
            process::{CommandExt, ExitStatusExt},
        },
    },
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc, Mutex, MutexGuard,
    },
    thread,
    time::{Duration, Instant},
};

use rushdino_supervisor::{
    channel::{recv_fd, CHANNEL_FD},
    protocol::{open, recv, seal, send, PROTOCOL},
};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::{
    journal::{now_ms, Journal},
    label::Label,
};

const MONITOR: Duration = Duration::from_millis(50);
const SERVER_LOSS_MS: u64 = 6_000;
const DRAIN_WAIT: Duration = Duration::from_secs(2);
const GRACE: Duration = Duration::from_secs(2);
const FORCE_BOUND: Duration = Duration::from_secs(3);
const READ_CHUNK: usize = 64 * 1024;
const MAX_ARGV: usize = 1024;
const INPUT_QUEUE_MAX: u64 = 128 * 1024;
const INPUT_MAX: usize = 64 * 1024;
const SESSION_INPUTS_MAX: usize = 4096;

pub struct Options {
    pub home: PathBuf,
    pub task: String,
    pub idle: Duration,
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

/// The one stop every trigger uses: SIGTERM for the grace, then a forced,
/// confirmed stop of whatever is left.
fn stop_domain(label: &Label) -> (bool, Value) {
    let graceful = label.terminate(GRACE);
    let (confirmed, mut summary) = label.stop(FORCE_BOUND);
    summary["forced"] = json!(summary["killSignals"].as_u64().unwrap_or(0) > 0);
    summary["graceful"] = graceful;
    (confirmed, summary)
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

fn errno_name(errno: i32) -> &'static str {
    match errno {
        libc::ENOENT => "ENOENT",
        libc::EACCES => "EACCES",
        libc::EPERM => "EPERM",
        libc::ENOEXEC => "ENOEXEC",
        libc::ENOTDIR => "ENOTDIR",
        libc::E2BIG => "E2BIG",
        libc::ENOMEM => "ENOMEM",
        _ => "EOTHER",
    }
}

fn obj(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap_or_default()
}

fn hex_id(value: &str) -> bool {
    value.len() == 32 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn quote(path: &Path) -> String {
    serde_json::to_string(&path.display().to_string()).expect("string")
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

    /// Executions from an earlier Supervisor, by their last journaled
    /// record: settled ones keep their outcome for duplicate detection, a
    /// stop in progress is finished with its reason, and a domain that still
    /// has members by its label is adopted. A domain from another host boot,
    /// or one whose members are gone, ended unobserved.
    fn recover(self: &Arc<Self>, records: &[Value], fault: Option<&str>) {
        let mut state = self.lock();
        let generation = json!({"boot": self.boot, "pid": std::process::id(), "helperSha256": self.helper_sha256, "journalFault": fault});
        self.record(&mut state, "generation", generation);
        state.journal_since_ms.get_or_insert_with(now_ms);
        let mut prepared: Vec<(String, Value, Value)> = Vec::new();
        for record in records {
            let execution = record["execution"].as_str().unwrap_or_default().to_owned();
            match record["kind"].as_str().unwrap_or_default() {
                "prepare" => prepared.push((execution, record.clone(), record.clone())),
                "launch" | "launch_failed" | "exited" | "stopping" | "stopped" | "adopted"
                | "lost" => {
                    if let Some(entry) = prepared.iter_mut().find(|(id, _, _)| *id == execution) {
                        entry.2 = record.clone();
                    }
                }
                _ => {}
            }
        }
        for (id, prepare, last) in prepared {
            let kind = last["kind"].as_str().unwrap_or("prepare").to_owned();
            let domain = prepare["domain"].as_str().unwrap_or_default().to_owned();
            let prepared_secs = prepare["atMs"].as_u64().unwrap_or(0) / 1000;
            let mut execution = Execution {
                digest: prepare["digest"].as_str().unwrap_or_default().to_owned(),
                phase: Phase::Stopped,
                receipt: self.receipt(&id, &domain, &prepare),
                launch: json!({"outcome": "launched"}),
                root_exit: None,
                stop_reason: None,
                cleanup: None,
                stop: Value::Null,
                deadline_ms: None,
                output: Output {
                    dir: self.options.home.join("d").join(&domain),
                },
                child: None,
                label: Arc::new(Label::since(&domain, prepared_secs)),
                session: None,
                idle_since: None,
            };
            match kind.as_str() {
                "launch_failed" => {
                    execution.phase = Phase::LaunchFailed;
                    execution.launch = last["launch"].clone();
                    execution.cleanup = Some("confirmed_stopped".into());
                }
                "exited" => {
                    execution.phase = Phase::Exited;
                    execution.root_exit = Some(last["rootExit"].clone());
                    execution.cleanup = Some("confirmed_stopped".into());
                }
                "stopped" => {
                    execution.stop_reason = last["reason"].as_str().map(str::to_owned);
                    execution.cleanup = last["cleanup"].as_str().map(str::to_owned);
                    execution.stop = last["stop"].clone();
                }
                "lost" => {
                    execution.lose(last["ended"].as_str().unwrap_or("unobserved"));
                }
                "stopping" => {
                    let reason = last["reason"].as_str().unwrap_or("stopped").to_owned();
                    execution.phase = Phase::Stopping;
                    execution.stop_reason = Some(reason.clone());
                    state.executions.insert(id.clone(), execution);
                    self.begin_stop(&mut state, &id, &reason, true);
                    continue;
                }
                _ => {
                    let recorded = kind != "prepare";
                    execution.launch = json!({"outcome": "launched", "launchRecorded": recorded});
                    if prepare["boot"].as_str() != Some(self.boot.as_str()) {
                        let stop = execution.lose("host_rebooted");
                        self.record(
                            &mut state,
                            "lost",
                            json!({"execution": id, "ended": "host_rebooted", "preparedBoot": prepare["boot"], "stop": stop}),
                        );
                    } else if execution.label.members() == Some(0) {
                        let stop = execution.lose("unobserved");
                        self.record(
                            &mut state,
                            "lost",
                            json!({"execution": id, "ended": "unobserved", "launchRecorded": recorded, "stop": stop}),
                        );
                    } else {
                        execution.phase = Phase::Running;
                        execution.launch["adopted"] = json!(true);
                        execution.deadline_ms = prepare["deadlineMs"].as_u64();
                        if prepare["session"] == true {
                            execution.session = Some(Session {
                                queue: None,
                                pending: Arc::new(AtomicU64::new(0)),
                                digests: Vec::new(),
                                bytes: 0,
                                closed: true,
                            });
                        }
                        let members = execution.label.members();
                        self.record(
                            &mut state,
                            "adopted",
                            json!({"execution": id, "members": members, "launchRecorded": recorded, "deadlineMs": execution.deadline_ms}),
                        );
                        let expired = execution.deadline_ms.is_some_and(|d| now_ms() >= d);
                        state.executions.insert(id.clone(), execution);
                        if expired {
                            self.begin_stop(&mut state, &id, "deadline", false);
                        }
                        continue;
                    }
                }
            }
            state.executions.insert(id, execution);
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

    fn start(
        self: &Arc<Self>,
        state: &mut State,
        message: &Value,
        channel: Option<OwnedFd>,
    ) -> Value {
        let id = message["execution"].as_str().unwrap_or_default().to_owned();
        let digest = message["digest"].as_str().unwrap_or_default().to_owned();
        if let Some(existing) = state.executions.get(&id) {
            if existing.digest != digest {
                return json!({"error": "conflict"});
            }
            let mut reply = existing.status();
            reply["duplicate"] = json!(true);
            return reply;
        }
        if let Some(reason) = &state.blocked {
            return json!({"error": "blocked", "detail": reason});
        }
        let Some(request) = Launch::parse(message) else {
            return json!({"error": "invalid"});
        };
        let dir = self.options.home.join("d").join(&request.domain);
        if fs::create_dir_all(&dir).is_err() {
            return json!({"error": "sandbox_unavailable", "detail": "domain directory"});
        }
        let profile = format!(
            "{}\n(allow mach-lookup (global-name {}))\n(deny file-read* file-write* (subpath {}))\n",
            request.profile,
            serde_json::to_string(&Label::name(&request.domain)).expect("string"),
            quote(&self.options.home),
        );
        let policy = dir.join("policy.sb");
        if fs::write(&policy, &profile).is_err() {
            return json!({"error": "sandbox_unavailable", "detail": "policy write"});
        }
        if let Err(detail) = self.check_policy(&policy) {
            let _ = fs::remove_dir_all(&dir);
            return json!({"error": "sandbox_unavailable", "detail": detail});
        }
        let open_output = |name: &str| {
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(dir.join(name))
        };
        if open_output("stdout").is_err() || open_output("stderr").is_err() {
            return json!({"error": "sandbox_unavailable", "detail": "output files"});
        }
        let prepare = json!({
            "execution": id,
            "digest": digest,
            "domain": request.domain,
            "boot": self.boot,
            "argvSha256": hex::encode(Sha256::digest(serde_json::to_vec(&request.argv).expect("argv"))),
            "cwd": request.cwd,
            "envNames": request.env.keys().collect::<Vec<_>>(),
            "timeoutMs": request.timeout_ms,
            "deadlineMs": now_ms() + request.timeout_ms,
            "session": request.session,
            "script": request.script,
            "channel": channel.is_some(),
            "outputMax": request.output_max,
            "policySha256": hex::encode(Sha256::digest(profile.as_bytes())),
            "grantSha256": message["grant_sha256"],
        });
        if !self.record(state, "prepare", prepare.clone()) {
            return json!({"error": "journal_unavailable"});
        }
        let label = Arc::new(Label::new(&request.domain));
        let (launch, child) = self.spawn(&request, &policy, &dir, channel);
        let mut execution = Execution {
            digest,
            phase: Phase::Running,
            receipt: self.receipt(&id, &request.domain, &prepare),
            launch: launch.clone(),
            root_exit: None,
            stop_reason: None,
            cleanup: None,
            stop: Value::Null,
            deadline_ms: prepare["deadlineMs"].as_u64(),
            output: Output { dir },
            child: None,
            label,
            session: None,
            idle_since: None,
        };
        match child {
            Some(mut child) => {
                let pid = child.id();
                if let Some(stdin) = child.stdin.take() {
                    execution.session = Some(writer(stdin));
                }
                execution.child = Some(child);
                if !self.record(state, "launch", json!({"execution": id, "rootPid": pid})) {
                    execution.phase = Phase::Stopping;
                }
            }
            None => {
                execution.phase = Phase::LaunchFailed;
                execution.cleanup = Some("confirmed_stopped".into());
                self.record(
                    state,
                    "launch_failed",
                    json!({"execution": id, "launch": launch}),
                );
            }
        }
        let reply = execution.status();
        let stopping = execution.phase == Phase::Stopping;
        state.executions.insert(id.clone(), execution);
        if stopping {
            self.begin_stop(state, &id, "journal_failure", true);
        }
        reply
    }

    fn check_policy(&self, policy: &Path) -> Result<(), String> {
        let out = Command::new(&self.exe)
            .arg("check-policy")
            .arg(policy)
            .env_clear()
            .stdin(Stdio::null())
            .output()
            .map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&out.stderr)
                .trim()
                .chars()
                .take(300)
                .collect())
        }
    }

    /// Spawns the domain's drainer, then the trampoline or script worker,
    /// which enters the policy before it runs the workload and reports a
    /// pre-exec failure on its status pipe. The workload writes into pipes
    /// only the drainer reads, so its output survives the Supervisor.
    fn spawn(
        &self,
        request: &Launch,
        policy: &Path,
        dir: &Path,
        channel: Option<OwnedFd>,
    ) -> (Value, Option<Child>) {
        let failed = |stage: &str, error: Value| {
            (
                json!({"outcome": "launch_failed", "stage": stage, "error": error}),
                None,
            )
        };
        let (
            Some((status_read, status_write)),
            Some((out_read, out_write)),
            Some((err_read, err_write)),
        ) = (pipe(), pipe(), pipe())
        else {
            return failed("pipes", Value::Null);
        };
        let drained = Command::new(&self.exe)
            .arg("drain")
            .arg(dir)
            .arg(request.output_max.to_string())
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .inherit_as(&[(out_read.as_raw_fd(), 3), (err_read.as_raw_fd(), 4)])
            .spawn();
        drop((out_read, err_read));
        match drained {
            Ok(mut drainer) => {
                thread::spawn(move || drainer.wait());
            }
            Err(error) => return failed("drainer", json!({"message": error.to_string()})),
        }
        let status_fd = status_write.as_raw_fd();
        // SAFETY: fcntl on an owned descriptor; the trampoline must inherit it.
        unsafe { libc::fcntl(status_fd, libc::F_SETFD, 0) };
        let mut command = Command::new(&self.exe);
        let channel_arg = channel
            .as_ref()
            .map_or("-".to_owned(), |c| c.as_raw_fd().to_string());
        if request.script {
            command
                .arg("script")
                .arg(policy)
                .arg(&request.cwd)
                .arg(status_fd.to_string())
                .arg(&channel_arg);
        } else {
            command
                .arg("exec")
                .arg(policy)
                .arg(&request.cwd)
                .arg(status_fd.to_string())
                .arg(&channel_arg)
                .arg("--")
                .args(&request.argv);
        }
        if let Some(raw) = channel.as_ref().map(AsRawFd::as_raw_fd) {
            // SAFETY: the hook only clears close-on-exec in the forked child.
            unsafe {
                command.pre_exec(move || {
                    libc::fcntl(raw, libc::F_SETFD, 0);
                    Ok(())
                });
            }
        }
        let spawned = command
            .env_clear()
            .envs(&request.env)
            .stdin(if request.session {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::from(out_write))
            .stderr(Stdio::from(err_write))
            .spawn();
        drop(status_write);
        drop(channel);
        let mut child = match spawned {
            Ok(child) => child,
            Err(error) => return failed("trampoline", json!({"message": error.to_string()})),
        };
        let mut report = Vec::new();
        let _ = (&status_read).take(8).read_to_end(&mut report);
        if report.len() < 8 {
            return (json!({"outcome": "launched"}), Some(child));
        }
        let stage = match u32::from_le_bytes(report[0..4].try_into().expect("4 bytes")) {
            1 => "policy",
            2 => "cwd",
            _ => "exec",
        };
        let errno = i32::from_le_bytes(report[4..8].try_into().expect("4 bytes"));
        let _ = child.wait();
        failed(stage, json!({"name": errno_name(errno), "errno": errno}))
    }

    fn begin_stop(
        self: &Arc<Self>,
        state: &mut State,
        id: &str,
        reason: &str,
        resumed: bool,
    ) -> bool {
        let Some(execution) = state.executions.get_mut(id) else {
            return false;
        };
        if execution.phase != Phase::Running && !(resumed && execution.phase == Phase::Stopping) {
            return false;
        }
        execution.phase = Phase::Stopping;
        execution.stop_reason = Some(reason.to_owned());
        if let Some(session) = execution.session.as_mut() {
            session.close();
        }
        let label = execution.label.clone();
        let _ = state
            .journal
            .append("stopping", obj(json!({"execution": id, "reason": reason})));
        let supervisor = self.clone();
        let id = id.to_owned();
        thread::spawn(move || {
            let (confirmed, summary) = stop_domain(&label);
            let mut state = supervisor.lock();
            let Some(execution) = state.executions.get_mut(&id) else {
                return;
            };
            if let Some(child) = execution.child.as_mut() {
                if let Ok(Some(status)) = child.try_wait() {
                    execution.root_exit =
                        Some(json!({"code": status.code(), "signal": status.signal()}));
                }
            }
            execution.phase = Phase::Stopped;
            let cleanup = if confirmed {
                "confirmed_stopped"
            } else {
                "unconfirmed"
            };
            execution.cleanup = Some(cleanup.to_owned());
            execution.stop = summary.clone();
            let reason = execution.stop_reason.clone();
            let recorded = supervisor.record(
                &mut state,
                "stopped",
                json!({"execution": id, "reason": reason, "cleanup": cleanup, "stop": summary}),
            );
            if !confirmed || !recorded {
                state
                    .blocked
                    .get_or_insert_with(|| "unconfirmed cleanup".to_owned());
            }
        });
        true
    }

    fn monitor(self: Arc<Self>) {
        loop {
            thread::sleep(MONITOR);
            let mut ended = Vec::new();
            {
                let mut state = self.lock();
                let ids: Vec<String> = state
                    .executions
                    .iter()
                    .filter(|(_, e)| e.phase == Phase::Running)
                    .map(|(id, _)| id.clone())
                    .collect();
                for id in ids {
                    let execution = state.executions.get_mut(&id).expect("listed");
                    if execution.output.truncated() {
                        self.begin_stop(&mut state, &id, "output_limit", false);
                        continue;
                    }
                    if execution.deadline_ms.is_some_and(|d| now_ms() >= d) {
                        self.begin_stop(&mut state, &id, "deadline", false);
                        continue;
                    }
                    if execution.root_exit.is_none() {
                        if let Some(Ok(Some(status))) =
                            execution.child.as_mut().map(Child::try_wait)
                        {
                            execution.root_exit =
                                Some(json!({"code": status.code(), "signal": status.signal()}));
                        }
                    }
                    if execution.root_exit.is_some() || execution.child.is_none() {
                        ended.push((id, execution.label.clone()));
                    }
                }
                self.watch_server(&mut state);
                let idle = state.executions.values().all(|e| !e.phase.active())
                    && state.last_activity.elapsed() >= self.options.idle;
                if idle {
                    let _ = fs::remove_file(self.options.home.join("c"));
                    std::process::exit(0);
                }
            }
            for (id, label) in ended {
                if label.members() != Some(0) {
                    continue;
                }
                let mut state = self.lock();
                let Some(execution) = state.executions.get_mut(&id) else {
                    continue;
                };
                if execution.phase != Phase::Running {
                    continue;
                }
                let drained = execution.output.drained();
                if !drained
                    && execution
                        .idle_since
                        .get_or_insert_with(Instant::now)
                        .elapsed()
                        < DRAIN_WAIT
                {
                    continue;
                }
                if execution.child.is_none() {
                    let mut stop = execution.lose("unobserved");
                    stop["outputDrained"] = json!(drained);
                    execution.stop = stop.clone();
                    self.record(
                        &mut state,
                        "lost",
                        json!({"execution": id, "ended": "unobserved", "stop": stop}),
                    );
                    continue;
                }
                execution.phase = Phase::Exited;
                execution.cleanup = Some("confirmed_stopped".into());
                if let Some(session) = execution.session.as_mut() {
                    session.close();
                }
                let root_exit = execution.root_exit.clone();
                self.record(
                    &mut state,
                    "exited",
                    json!({"execution": id, "rootExit": root_exit, "outputDrained": drained}),
                );
            }
        }
    }

    /// Journals the server's absence once no valid message arrived within
    /// the bound while a domain is active. Absence is not a stop trigger.
    fn watch_server(self: &Arc<Self>, state: &mut State) {
        let active = state.executions.values().any(|e| e.phase.active());
        let silent = now_ms().saturating_sub(state.last_contact_ms);
        if active && !state.server_absent && silent > SERVER_LOSS_MS {
            state.server_absent = true;
            let last = state.last_contact_ms;
            self.record(
                state,
                "server_absent",
                json!({"lastContactMs": last, "boundMs": SERVER_LOSS_MS}),
            );
        }
    }
}

impl Supervisor {
    /// Applies one sequenced input. A repeated sequence with the same digest
    /// is acknowledged without writing again; a gap, a changed digest or a
    /// closed session is refused, and a full queue answers at once.
    fn input(self: &Arc<Self>, state: &mut State, message: &Value) -> Value {
        let id = message["execution"].as_str().unwrap_or_default().to_owned();
        let (Some(seq), Some(digest)) = (message["seq"].as_u64(), message["sha256"].as_str())
        else {
            return json!({"error": "invalid"});
        };
        let Some(bytes) = message["data"].as_str().and_then(|d| hex::decode(d).ok()) else {
            return json!({"error": "invalid"});
        };
        if seq == 0 || bytes.len() > INPUT_MAX || hex::encode(Sha256::digest(&bytes)) != digest {
            return json!({"error": "invalid"});
        }
        let close = message["close"] == true;
        let Some(execution) = state.executions.get(&id) else {
            return json!({"error": "unknown-execution"});
        };
        let Some(session) = execution.session.as_ref() else {
            return json!({"error": "not-session"});
        };
        let next = session.digests.len() as u64 + 1;
        if seq < next {
            return if session.digests[(seq - 1) as usize] == digest {
                json!({"seq": seq, "duplicate": true, "session": session.status()})
            } else {
                json!({"error": "conflict"})
            };
        }
        if seq > next {
            return json!({"error": "sequence-gap", "expected": next});
        }
        if execution.phase != Phase::Running || session.closed {
            let reason = if session.closed && execution.phase == Phase::Running {
                "input_closed".to_owned()
            } else {
                execution
                    .stop_reason
                    .clone()
                    .unwrap_or_else(|| execution.phase.label().to_owned())
            };
            return json!({"error": "closed", "reason": reason});
        }
        let pending = session.pending.load(Ordering::SeqCst);
        if session.digests.len() >= SESSION_INPUTS_MAX
            || pending + bytes.len() as u64 > INPUT_QUEUE_MAX
        {
            return json!({"error": "saturated", "pendingBytes": pending});
        }
        let recorded = json!({"execution": id, "inputSeq": seq, "sha256": digest, "bytes": bytes.len(), "close": close});
        if !self.record(state, "input", recorded) {
            return json!({"error": "journal_unavailable"});
        }
        let Some(session) = state
            .executions
            .get_mut(&id)
            .and_then(|e| e.session.as_mut())
        else {
            return json!({"error": "closed", "reason": "journal_failure"});
        };
        let size = bytes.len() as u64;
        if let (false, Some(queue)) = (bytes.is_empty(), session.queue.as_ref()) {
            session.pending.fetch_add(size, Ordering::SeqCst);
            if queue.send(bytes).is_err() {
                session.pending.fetch_sub(size, Ordering::SeqCst);
            }
        }
        session.digests.push(digest.to_owned());
        session.bytes += size;
        if close {
            session.close();
        }
        json!({"seq": seq, "duplicate": false, "session": session.status()})
    }
}

/// Writes queued input to the session's stdin in order; stdin closes when
/// the queue does. A broken pipe drops later input.
fn writer(mut stdin: ChildStdin) -> Session {
    let (queue, inputs) = mpsc::channel::<Vec<u8>>();
    let pending = Arc::new(AtomicU64::new(0));
    let counter = pending.clone();
    thread::spawn(move || {
        let mut broken = false;
        for chunk in inputs {
            broken = broken || stdin.write_all(&chunk).is_err();
            counter.fetch_sub(chunk.len() as u64, Ordering::SeqCst);
        }
    });
    Session {
        queue: Some(queue),
        pending,
        digests: Vec::new(),
        bytes: 0,
        closed: false,
    }
}

struct Launch {
    domain: String,
    argv: Vec<String>,
    cwd: PathBuf,
    env: std::collections::BTreeMap<String, String>,
    timeout_ms: u64,
    output_max: u64,
    profile: String,
    session: bool,
    script: bool,
}

impl Launch {
    fn parse(message: &Value) -> Option<Self> {
        let argv: Vec<String> = message["argv"]
            .as_array()?
            .iter()
            .map(|a| a.as_str().map(str::to_owned))
            .collect::<Option<_>>()?;
        let env = message["env"]
            .as_object()?
            .iter()
            .map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
            .collect::<Option<_>>()?;
        let cwd = PathBuf::from(message["cwd"].as_str()?);
        let domain = message["domain"].as_str()?.to_owned();
        let launch = Self {
            domain,
            argv,
            cwd,
            env,
            timeout_ms: message["timeout_ms"].as_u64().filter(|t| *t > 0)?,
            output_max: message["output_max"].as_u64().filter(|m| *m > 0)?,
            profile: message["profile"].as_str()?.to_owned(),
            session: message["session"].as_bool().unwrap_or(false),
            script: message["script"].as_bool().unwrap_or(false),
        };
        let valid = launch.argv.is_empty() == launch.script
            && !(launch.script && launch.session)
            && launch.argv.len() <= MAX_ARGV
            && launch.argv.iter().all(|a| !a.contains('\0'))
            && launch.cwd.is_absolute()
            && hex_id(&launch.domain);
        valid.then_some(launch)
    }
}

/// A pipe whose ends close on exec unless handed on explicitly.
fn pipe() -> Option<(File, File)> {
    let mut fds = [0; 2];
    // SAFETY: pipe fills two descriptors, owned from here on.
    unsafe {
        if libc::pipe(fds.as_mut_ptr()) != 0 {
            return None;
        }
        for fd in fds {
            libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
        }
        Some((File::from_raw_fd(fds[0]), File::from_raw_fd(fds[1])))
    }
}

trait InheritAs {
    /// Starts the child in its own session holding each `(from, to)`
    /// descriptor at `to` and nothing above them.
    fn inherit_as(&mut self, fds: &[(i32, i32)]) -> &mut Self;
}

impl InheritAs for Command {
    fn inherit_as(&mut self, fds: &[(i32, i32)]) -> &mut Self {
        use std::os::unix::process::CommandExt;
        let fds = fds.to_vec();
        // SAFETY: only async-signal-safe calls between fork and exec.
        unsafe {
            self.pre_exec(move || {
                let mut high = Vec::with_capacity(fds.len());
                for (from, to) in &fds {
                    let copy = libc::fcntl(*from, libc::F_DUPFD, 64);
                    if copy < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    high.push((copy, *to));
                }
                let last = high.iter().map(|(_, to)| *to).max().unwrap_or(2);
                for (copy, to) in high {
                    if libc::dup2(copy, to) < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    libc::close(copy);
                }
                for fd in last + 1..4096 {
                    libc::close(fd);
                }
                libc::setsid();
                Ok(())
            })
        }
    }
}

/// `drain DIR MAX`: copies a domain's stdout (fd 3) and stderr (fd 4) into
/// `DIR/stdout` and `DIR/stderr` up to MAX bytes in total. The stream that
/// crosses the bound is closed and `DIR/truncated` marks it; `DIR/drained`
/// marks that both streams reached end of file. It holds no authority and
/// outlives a Supervisor that dies.
pub fn drain(args: &[String]) -> i32 {
    let (Some(dir), Some(max)) = (
        args.first(),
        args.get(1).and_then(|m| m.parse::<u64>().ok()),
    ) else {
        return 2;
    };
    // SAFETY: ignoring SIGPIPE/SIGHUP keeps the copy running without a terminal.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
        libc::signal(libc::SIGHUP, libc::SIG_IGN);
    }
    let dir = PathBuf::from(dir);
    let total = Arc::new(AtomicU64::new(0));
    let copies: Vec<_> = [(3, "stdout"), (4, "stderr")]
        .into_iter()
        .map(|(fd, name)| {
            let (dir, total) = (dir.clone(), total.clone());
            thread::spawn(move || {
                // SAFETY: the Supervisor handed this descriptor to the drainer alone.
                let pipe = unsafe { File::from_raw_fd(fd) };
                let file = OpenOptions::new().append(true).open(dir.join(name));
                if let Ok(file) = file {
                    copy_bounded(pipe, file, &total, max, &dir);
                }
            })
        })
        .collect();
    for copy in copies {
        let _ = copy.join();
    }
    let _ = File::create(dir.join("drained")).and_then(|f| f.sync_all());
    0
}

fn copy_bounded(mut pipe: File, mut file: File, total: &AtomicU64, max: u64, dir: &Path) {
    let mut buffer = vec![0u8; READ_CHUNK];
    loop {
        let n = match pipe.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(n) => n as u64,
        };
        let before = total.fetch_add(n, Ordering::SeqCst);
        let room = max.saturating_sub(before).min(n);
        if room > 0 {
            let _ = file.write_all(&buffer[..usize::try_from(room).expect("chunk")]);
        }
        if room < n {
            let _ = File::create(dir.join("truncated"));
            break;
        }
    }
    let _ = file.sync_all();
}

/// `check-policy FILE`: exit 0 when the policy compiles and applies.
pub fn check_policy(path: &Path) -> i32 {
    match fs::read_to_string(path)
        .map_err(|e| e.to_string())
        .and_then(|p| crate::label::apply(&p))
    {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("{error}");
            1
        }
    }
}

/// Leaves the caller's session, keeps only stdio, the status descriptor
/// and the task channel, which moves to fd 3, then enters the policy and
/// the working directory. Returns the status descriptor; a failure is
/// reported on it as `[stage, errno]` and returned as the exit code.
pub fn enter(policy: &str, cwd: &str, status_fd: i32, channel: Option<i32>) -> Result<i32, i32> {
    let mut status_fd = status_fd;
    // SAFETY: single-threaded process before exec; plain descriptor calls.
    unsafe {
        libc::setsid();
        if let Some(channel) = channel {
            if status_fd == CHANNEL_FD {
                status_fd = libc::fcntl(status_fd, libc::F_DUPFD, CHANNEL_FD + 1);
            }
            if channel != CHANNEL_FD {
                libc::dup2(channel, CHANNEL_FD);
            }
            libc::fcntl(CHANNEL_FD, libc::F_SETFD, 0);
        }
        libc::fcntl(status_fd, libc::F_SETFD, libc::FD_CLOEXEC);
        for fd in 3..4096 {
            if fd != status_fd && !(channel.is_some() && fd == CHANNEL_FD) {
                libc::close(fd);
            }
        }
    }
    let profile = match fs::read_to_string(policy) {
        Ok(profile) => profile,
        Err(error) => return Err(report(status_fd, 1, error.raw_os_error().unwrap_or(0))),
    };
    if crate::label::apply(&profile).is_err() {
        return Err(report(status_fd, 1, libc::EPERM));
    }
    if let Err(error) = std::env::set_current_dir(cwd) {
        return Err(report(status_fd, 2, error.raw_os_error().unwrap_or(0)));
    }
    Ok(status_fd)
}

fn report(status_fd: i32, stage: u32, errno: i32) -> i32 {
    let mut bytes = stage.to_le_bytes().to_vec();
    bytes.extend_from_slice(&errno.to_le_bytes());
    // SAFETY: writes a local buffer to the owned status descriptor.
    unsafe { libc::write(status_fd, bytes.as_ptr().cast(), bytes.len()) };
    127
}

/// `exec POLICY CWD STATUS_FD CHANNEL -- ARGV...`: the trampoline. CHANNEL
/// is `-` or the inherited task channel. It enters the domain, then execs;
/// a failed exec is reported like a failed entry.
pub fn trampoline(args: &[String]) -> i32 {
    let (Some(policy), Some(cwd), Some(fd), Some(channel), Some(separator)) = (
        args.first(),
        args.get(1),
        args.get(2),
        args.get(3),
        args.get(4),
    ) else {
        return 2;
    };
    let (Ok(status_fd), Ok(channel)) = (
        fd.parse::<i32>(),
        match channel.as_str() {
            "-" => Ok(None),
            fd => fd.parse::<i32>().map(Some),
        },
    ) else {
        return 2;
    };
    let argv = &args[5..];
    if separator != "--" || argv.is_empty() {
        return 2;
    }
    let status_fd = match enter(policy, cwd, status_fd, channel) {
        Ok(fd) => fd,
        Err(code) => return code,
    };
    use std::os::unix::process::CommandExt;
    let error = Command::new(&argv[0]).args(&argv[1..]).exec();
    report(status_fd, 3, error.raw_os_error().unwrap_or(0))
}
