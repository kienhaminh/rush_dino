//! One Supervisor per command task: authenticated control socket, durable
//! prepare/launch records around every spawn, and per-execution Seatbelt
//! domains that are observed and stopped by label.
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{
            fs::{OpenOptionsExt, PermissionsExt},
            net::{UnixListener, UnixStream},
            process::ExitStatusExt,
        },
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex, MutexGuard,
    },
    thread,
    time::{Duration, Instant},
};

use rushdino_supervisor::protocol::{open, recv, seal, send, PROTOCOL};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::{journal::Journal, label::Label};

const MONITOR: Duration = Duration::from_millis(50);
const STOP_BOUND: Duration = Duration::from_secs(5);
const READ_CHUNK: usize = 64 * 1024;
const MAX_ARGV: usize = 1024;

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
}

impl Phase {
    fn label(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Stopping => "stopping",
            Self::Exited => "exited",
            Self::Stopped => "stopped",
            Self::LaunchFailed => "launch_failed",
        }
    }

    fn active(self) -> bool {
        matches!(self, Self::Running | Self::Stopping)
    }
}

struct Output {
    total: AtomicU64,
    stdout: AtomicU64,
    stderr: AtomicU64,
    truncated: AtomicBool,
    open_streams: AtomicUsize,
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
    deadline: Option<Instant>,
    output: Arc<Output>,
    child: Option<Child>,
    label: Arc<Label>,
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
            "stdoutBytes": self.output.stdout.load(Ordering::SeqCst),
            "stderrBytes": self.output.stderr.load(Ordering::SeqCst),
            "truncated": self.output.truncated.load(Ordering::SeqCst),
        })
    }
}

struct State {
    server_gen: i64,
    blocked: Option<String>,
    journal: Journal,
    executions: HashMap<String, Execution>,
    last_activity: Instant,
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
            executions: HashMap::new(),
            last_activity: Instant::now(),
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

    /// Executions from an earlier Supervisor: kept for duplicate detection;
    /// any still-live domain is stopped, never adopted silently.
    fn recover(self: &Arc<Self>, records: &[Value], fault: Option<&str>) {
        let mut state = self.lock();
        let mut prepared: Vec<(String, Value, &'static str)> = Vec::new();
        for record in records {
            let execution = record["execution"].as_str().unwrap_or_default().to_owned();
            let phase = match record["kind"].as_str().unwrap_or_default() {
                "prepare" => {
                    prepared.push((execution, record.clone(), "prepared"));
                    continue;
                }
                "launch" => "running",
                "launch_failed" => "launch_failed",
                "exited" => "exited",
                "stopped" => "stopped",
                _ => continue,
            };
            if let Some(entry) = prepared.iter_mut().find(|(id, _, _)| *id == execution) {
                entry.2 = phase;
            }
        }
        for (id, prepare, phase) in prepared {
            let domain = prepare["domain"].as_str().unwrap_or_default().to_owned();
            let label = Arc::new(Label::new(&domain));
            let terminal = matches!(phase, "launch_failed" | "exited" | "stopped");
            let mut execution = Execution {
                digest: prepare["digest"].as_str().unwrap_or_default().to_owned(),
                phase: match phase {
                    "launch_failed" => Phase::LaunchFailed,
                    "exited" => Phase::Exited,
                    _ => Phase::Stopped,
                },
                receipt: self.receipt(&id, &domain, &prepare),
                launch: json!({"outcome": if phase == "launch_failed" { "launch_failed" } else { "launched" }}),
                root_exit: None,
                stop_reason: (!terminal).then(|| "supervisor_lost".to_owned()),
                cleanup: terminal.then(|| "confirmed_stopped".to_owned()),
                stop: Value::Null,
                deadline: None,
                output: Arc::new(Output {
                    total: AtomicU64::new(0),
                    stdout: AtomicU64::new(0),
                    stderr: AtomicU64::new(0),
                    truncated: AtomicBool::new(false),
                    open_streams: AtomicUsize::new(0),
                }),
                child: None,
                label: label.clone(),
            };
            if !terminal {
                let (confirmed, summary) = label.stop(STOP_BOUND);
                execution.cleanup = Some(
                    if confirmed {
                        "confirmed_stopped"
                    } else {
                        "unconfirmed"
                    }
                    .to_owned(),
                );
                execution.stop = summary.clone();
                self.record(
                    &mut state,
                    "stopped",
                    json!({"execution": id, "reason": "supervisor_lost", "cleanup": execution.cleanup, "stop": summary}),
                );
            }
            state.executions.insert(id, execution);
        }
        let generation = json!({"boot": self.boot, "pid": std::process::id(), "helperSha256": self.helper_sha256, "journalFault": fault});
        self.record(&mut state, "generation", generation);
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
            Some(message) => self.dispatch(&message),
            None => json!({"error": "unauthenticated"}),
        };
        let _ = send(&mut connection, &seal(&self.key, reply));
    }

    fn dispatch(self: &Arc<Self>, message: &Value) -> Value {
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
            return json!({
                "protocol": PROTOCOL,
                "boot": self.boot,
                "helper_sha256": self.helper_sha256,
                "pid": std::process::id(),
                "blocked": state.blocked,
            });
        }
        if generation != state.server_gen {
            return json!({"error": "stale-generation"});
        }
        match message["type"].as_str() {
            Some("start") => self.start(&mut state, message),
            Some("status") => {
                let id = message["execution"].as_str().unwrap_or_default();
                state
                    .executions
                    .get(id)
                    .map_or_else(|| json!({"error": "unknown-execution"}), Execution::status)
            }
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

    fn start(self: &Arc<Self>, state: &mut State, message: &Value) -> Value {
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
        let (Ok(stdout_file), Ok(stderr_file)) = (open_output("stdout"), open_output("stderr"))
        else {
            return json!({"error": "sandbox_unavailable", "detail": "output files"});
        };
        let prepare = json!({
            "execution": id,
            "digest": digest,
            "domain": request.domain,
            "boot": self.boot,
            "argvSha256": hex::encode(Sha256::digest(serde_json::to_vec(&request.argv).expect("argv"))),
            "cwd": request.cwd,
            "envNames": request.env.keys().collect::<Vec<_>>(),
            "timeoutMs": request.timeout_ms,
            "outputMax": request.output_max,
            "policySha256": hex::encode(Sha256::digest(profile.as_bytes())),
            "grantSha256": message["grant_sha256"],
        });
        if !self.record(state, "prepare", prepare.clone()) {
            return json!({"error": "journal_unavailable"});
        }
        let label = Arc::new(Label::new(&request.domain));
        let output = Arc::new(Output {
            total: AtomicU64::new(0),
            stdout: AtomicU64::new(0),
            stderr: AtomicU64::new(0),
            truncated: AtomicBool::new(false),
            open_streams: AtomicUsize::new(2),
        });
        let (launch, child) = self.spawn(&request, &policy);
        let mut execution = Execution {
            digest,
            phase: Phase::Running,
            receipt: self.receipt(&id, &request.domain, &prepare),
            launch: launch.clone(),
            root_exit: None,
            stop_reason: None,
            cleanup: None,
            stop: Value::Null,
            deadline: Some(Instant::now() + Duration::from_millis(request.timeout_ms)),
            output: output.clone(),
            child: None,
            label,
        };
        match child {
            Some(mut child) => {
                let pid = child.id();
                reader(
                    child.stdout.take(),
                    stdout_file,
                    output.clone(),
                    request.output_max,
                    true,
                );
                reader(
                    child.stderr.take(),
                    stderr_file,
                    output.clone(),
                    request.output_max,
                    false,
                );
                execution.child = Some(child);
                if !self.record(state, "launch", json!({"execution": id, "rootPid": pid})) {
                    execution.phase = Phase::Stopping;
                }
            }
            None => {
                execution.phase = Phase::LaunchFailed;
                execution.cleanup = Some("confirmed_stopped".into());
                output.open_streams.store(0, Ordering::SeqCst);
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

    /// Spawns the trampoline, which enters the policy before it execs the
    /// workload and reports a pre-exec failure on its status pipe.
    fn spawn(&self, request: &Launch, policy: &Path) -> (Value, Option<Child>) {
        let mut fds = [0; 2];
        // SAFETY: pipe fills two descriptors.
        if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
            return (
                json!({"outcome": "launch_failed", "stage": "status_pipe", "error": null}),
                None,
            );
        }
        // SAFETY: both descriptors were just created and are owned here.
        let (status_read, status_write) =
            unsafe { (File::from_raw_fd(fds[0]), File::from_raw_fd(fds[1])) };
        // SAFETY: fcntl on an owned descriptor.
        unsafe { libc::fcntl(fds[0], libc::F_SETFD, libc::FD_CLOEXEC) };
        let spawned = Command::new(&self.exe)
            .arg("exec")
            .arg(policy)
            .arg(&request.cwd)
            .arg(fds[1].to_string())
            .arg("--")
            .args(&request.argv)
            .env_clear()
            .envs(&request.env)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        drop(status_write);
        let mut child = match spawned {
            Ok(child) => child,
            Err(error) => {
                return (
                    json!({"outcome": "launch_failed", "stage": "trampoline", "error": {"message": error.to_string()}}),
                    None,
                )
            }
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
        (
            json!({"outcome": "launch_failed", "stage": stage, "error": {"name": errno_name(errno), "errno": errno}}),
            None,
        )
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
        let label = execution.label.clone();
        let _ = state
            .journal
            .append("stopping", obj(json!({"execution": id, "reason": reason})));
        let supervisor = self.clone();
        let id = id.to_owned();
        thread::spawn(move || {
            let (confirmed, summary) = label.stop(STOP_BOUND);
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
            let mut exited = Vec::new();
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
                    if execution.output.truncated.load(Ordering::SeqCst) {
                        self.begin_stop(&mut state, &id, "output_limit", false);
                        continue;
                    }
                    if execution.deadline.is_some_and(|d| Instant::now() >= d) {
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
                    if execution.root_exit.is_some() {
                        exited.push((id, execution.label.clone(), execution.output.clone()));
                    }
                }
                let idle = state.executions.values().all(|e| !e.phase.active())
                    && state.last_activity.elapsed() >= self.options.idle;
                if idle {
                    let _ = fs::remove_file(self.options.home.join("c"));
                    std::process::exit(0);
                }
            }
            for (id, label, output) in exited {
                if label.members() != Some(0) || output.open_streams.load(Ordering::SeqCst) > 0 {
                    continue;
                }
                let mut state = self.lock();
                let Some(execution) = state.executions.get_mut(&id) else {
                    continue;
                };
                if execution.phase != Phase::Running {
                    continue;
                }
                execution.phase = Phase::Exited;
                execution.cleanup = Some("confirmed_stopped".into());
                let root_exit = execution.root_exit.clone();
                self.record(
                    &mut state,
                    "exited",
                    json!({"execution": id, "rootExit": root_exit}),
                );
            }
        }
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
        };
        let valid = !launch.argv.is_empty()
            && launch.argv.len() <= MAX_ARGV
            && launch.argv.iter().all(|a| !a.contains('\0'))
            && launch.cwd.is_absolute()
            && hex_id(&launch.domain);
        valid.then_some(launch)
    }
}

/// Copies one stream into its file until the shared output bound; past the
/// bound the pipe is closed and the domain is marked truncated.
fn reader(
    pipe: Option<impl Read + Send + 'static>,
    mut file: File,
    output: Arc<Output>,
    max: u64,
    stdout: bool,
) {
    let Some(mut pipe) = pipe else {
        output.open_streams.fetch_sub(1, Ordering::SeqCst);
        return;
    };
    thread::spawn(move || {
        let mut buffer = vec![0u8; READ_CHUNK];
        loop {
            let n = match pipe.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(n) => n as u64,
            };
            let before = output.total.fetch_add(n, Ordering::SeqCst);
            let room = max.saturating_sub(before).min(n);
            let counter = if stdout {
                &output.stdout
            } else {
                &output.stderr
            };
            if room > 0
                && file
                    .write_all(&buffer[..usize::try_from(room).expect("chunk")])
                    .is_ok()
            {
                counter.fetch_add(room, Ordering::SeqCst);
            }
            if room < n {
                output.truncated.store(true, Ordering::SeqCst);
                break;
            }
        }
        let _ = file.sync_all();
        output.open_streams.fetch_sub(1, Ordering::SeqCst);
    });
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

/// `exec POLICY CWD STATUS_FD -- ARGV...`: the trampoline. It leaves the
/// caller's session, keeps only stdio and its status descriptor, enters the
/// policy, then execs; any failure before the exec is reported as
/// `[stage, errno]`.
pub fn trampoline(args: &[String]) -> i32 {
    let (Some(policy), Some(cwd), Some(fd), Some(separator)) =
        (args.first(), args.get(1), args.get(2), args.get(3))
    else {
        return 2;
    };
    let Ok(status_fd) = fd.parse::<i32>() else {
        return 2;
    };
    let argv = &args[4..];
    if separator != "--" || argv.is_empty() {
        return 2;
    }
    // SAFETY: single-threaded process before exec; plain descriptor calls.
    unsafe {
        libc::setsid();
        libc::fcntl(status_fd, libc::F_SETFD, libc::FD_CLOEXEC);
        for fd in 3..4096 {
            if fd != status_fd {
                libc::close(fd);
            }
        }
    }
    let report = |stage: u32, errno: i32| -> i32 {
        let mut bytes = stage.to_le_bytes().to_vec();
        bytes.extend_from_slice(&errno.to_le_bytes());
        // SAFETY: writes a local buffer to the owned status descriptor.
        unsafe { libc::write(status_fd, bytes.as_ptr().cast(), bytes.len()) };
        127
    };
    let profile = match fs::read_to_string(policy) {
        Ok(profile) => profile,
        Err(error) => return report(1, error.raw_os_error().unwrap_or(0)),
    };
    if crate::label::apply(&profile).is_err() {
        return report(1, libc::EPERM);
    }
    if let Err(error) = std::env::set_current_dir(cwd) {
        return report(2, error.raw_os_error().unwrap_or(0));
    }
    use std::os::unix::process::CommandExt;
    let error = Command::new(&argv[0]).args(&argv[1..]).exec();
    report(3, error.raw_os_error().unwrap_or(0))
}
