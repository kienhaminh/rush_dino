mod protocol;

use protocol::{seal, send, sha256_file, verify, Journal, JournalError, PROTOCOL};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const HEARTBEAT_ABSENT_SECONDS: f64 = 6.0;
const MONITOR: Duration = Duration::from_millis(100);
const OUTPUT_CHUNK: u64 = 16384;
const ACTIVE: [&str; 4] = ["prepared", "launched", "running", "stopping"];
const TERMINAL: [&str; 3] = ["stopped", "exited", "unknown"];
const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";
const PROTECTED: [&str; 2] = [".rushdino", ".supervisor"];

struct Config {
    home: PathBuf,
    task: String,
    scan: PathBuf,
    scan_sha256: Option<String>,
    key: Vec<u8>,
    boot: String,
}

struct State {
    actor: PathBuf,
    journal: Journal,
    executions: HashMap<String, Map<String, Value>>,
    order: Vec<String>,
    requests: HashMap<String, String>,
    procs: HashMap<String, Child>,
    server_gen: i64,
    last_heartbeat: Option<f64>,
    absent: bool,
    fence: Option<String>,
    blocked: bool,
    journal_stop_started: bool,
    generation: i64,
}

struct Sup {
    cfg: Config,
    state: Mutex<State>,
}

fn continuous() -> f64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    ts.tv_sec as f64 + ts.tv_nsec as f64 / 1e9
}

fn wall(home: &Path) -> f64 {
    let real = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs_f64();
    let offset = fs::read_to_string(home.join("faults/supervisor-wall-offset"))
        .ok()
        .and_then(|s| s.trim().parse::<f64>().ok())
        .unwrap_or(0.0);
    real + offset
}

fn boot_id() -> String {
    let name = std::ffi::CString::new("kern.bootsessionuuid").unwrap();
    let mut buf = [0u8; 128];
    let mut len = buf.len();
    let rc = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            buf.as_mut_ptr().cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return String::new();
    }
    String::from_utf8_lossy(&buf[..len])
        .trim_end_matches('\0')
        .trim()
        .to_string()
}

fn fault(home: &Path, point: &str) {
    let marker = home.join("faults").join(point);
    if marker.exists() {
        let _ = fs::remove_file(&marker);
        unsafe { libc::kill(libc::getpid(), libc::SIGKILL) };
        loop {
            thread::sleep(Duration::from_secs(1));
        }
    }
}

fn log(event: &str, fields: Value) {
    let mut line = json!({"event": event, "t": SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs_f64()});
    if let (Some(obj), Some(extra)) = (line.as_object_mut(), fields.as_object()) {
        obj.extend(extra.clone());
    }
    eprintln!("{line}");
}

fn obj(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap_or_default()
}

fn quote(value: &str) -> String {
    serde_json::to_string(value).unwrap()
}

struct Policy {
    reads: Vec<String>,
    writes: Vec<String>,
    protected: Vec<String>,
    ports: Vec<u16>,
}

fn ancestors(path: &str) -> impl Iterator<Item = &Path> {
    Path::new(path).ancestors().skip(1)
}

fn profile(binary: &Path, directory: &Path, label: &str, policy: &Policy) -> String {
    let binary = binary.display().to_string();
    let directory = directory.display().to_string();
    let base = [
        "/System",
        "/usr",
        "/bin",
        "/sbin",
        "/dev",
        "/private/var/select",
    ];
    let exclusions: String = policy
        .protected
        .iter()
        .map(|p| format!(" (require-not (subpath {}))", quote(p)))
        .collect();
    let scope = |path: &str| format!("(require-all (subpath {}){exclusions})", quote(path));
    let mut text = format!(
        "(version 1)\n(deny default)\n(allow process-fork)\n(allow process-exec*)\n(allow sysctl-read)\n\
(allow signal (target self))\n(allow file-read-data (literal \"/\"))\n\
(allow file-read* file-map-executable (literal {}))\n(allow mach-lookup (global-name {}))\n\
(allow file-write* (literal \"/dev/null\"))\n",
        quote(&binary),
        quote(label)
    );
    let mut metadata = std::collections::BTreeSet::new();
    let roots = base
        .iter()
        .map(|r| r.to_string())
        .chain([binary.clone(), directory.clone()])
        .chain(policy.reads.iter().cloned())
        .chain(policy.writes.iter().cloned());
    for root in roots {
        metadata.extend(ancestors(&root).map(|a| a.display().to_string()));
    }
    for path in &metadata {
        text.push_str(&format!(
            "(allow file-read-metadata (literal {}))\n",
            quote(path)
        ));
    }
    for root in base {
        text.push_str(&format!(
            "(allow file-read* file-map-executable (subpath {}))\n",
            quote(root)
        ));
    }
    let mutation: String = policy
        .protected
        .iter()
        .flat_map(|p| ancestors(p))
        .filter(|a| {
            policy
                .writes
                .iter()
                .chain([&directory])
                .any(|w| a.starts_with(w))
        })
        .map(|a| {
            format!(
                " (require-not (literal {}))",
                quote(&a.display().to_string())
            )
        })
        .collect();
    for path in policy
        .reads
        .iter()
        .chain(policy.writes.iter())
        .chain([&directory])
    {
        text.push_str(&format!(
            "(allow file-read* file-map-executable {})\n",
            scope(path)
        ));
    }
    for path in policy.writes.iter().chain([&directory]) {
        text.push_str(&format!(
            "(allow file-write* (require-all (subpath {}){exclusions}{mutation}))\n",
            quote(path)
        ));
    }
    for port in &policy.ports {
        text.push_str(&format!(
            "(allow network-outbound (remote ip \"localhost:{port}\"))\n"
        ));
    }
    text
}

fn overlaps(a: &Path, b: &Path) -> bool {
    let resolve = |p: &Path| fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    [a.to_path_buf(), resolve(a)].iter().any(|a| {
        [b.to_path_buf(), resolve(b)]
            .iter()
            .any(|b| a.starts_with(b) || b.starts_with(a))
    })
}

fn grant_port(msg: &Value) -> Result<Option<u16>, ()> {
    match msg.get("grants") {
        None => Ok(None),
        Some(Value::Array(items)) if items.is_empty() => Ok(None),
        Some(Value::Array(items)) if items.len() == 1 => {
            let grant = items[0].as_object().ok_or(())?;
            let port = grant
                .get("port")
                .filter(|p| p.is_u64())
                .and_then(Value::as_u64);
            match (grant.len(), grant.get("kind").and_then(Value::as_str), port) {
                (2, Some("loopback-port"), Some(p)) if (1..=65535).contains(&p) => {
                    Ok(Some(p as u16))
                }
                _ => Err(()),
            }
        }
        _ => Err(()),
    }
}

fn port_list(msg: &Value) -> Option<Vec<u16>> {
    match msg.get("loopback_ports") {
        None => Some(vec![]),
        Some(Value::Array(items)) if items.len() <= 4 => items
            .iter()
            .map(|item| {
                item.as_u64()
                    .filter(|p| (1024..=65535).contains(p))
                    .map(|p| p as u16)
            })
            .collect(),
        _ => None,
    }
}

fn env_map(msg: &Value) -> Option<Vec<(String, String)>> {
    let valid_key = |k: &str| {
        !k.is_empty()
            && k.len() <= 64
            && !k.starts_with(|c: char| c.is_ascii_digit())
            && k.chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
    };
    match msg.get("env") {
        None => Some(vec![]),
        Some(Value::Object(items)) if items.len() <= 24 => items
            .iter()
            .map(|(k, v)| {
                let v = v.as_str()?;
                (valid_key(k) && v.len() <= 1024 && !v.contains('\0'))
                    .then(|| (k.clone(), v.to_string()))
            })
            .collect(),
        _ => None,
    }
}

fn mark_inherited_cloexec() {
    let Ok(entries) = fs::read_dir("/dev/fd") else {
        return;
    };
    let fds: Vec<i32> = entries
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse().ok())
        .filter(|fd| *fd > 2)
        .collect();
    for fd in fds {
        unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
    }
}

fn recv_with_fd(conn: &mut UnixStream) -> Result<(Value, Option<OwnedFd>), protocol::FrameError> {
    let mut header = [0u8; 4];
    let mut control = [0u8; 64];
    let mut iov = libc::iovec {
        iov_base: header.as_mut_ptr().cast(),
        iov_len: header.len(),
    };
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = control.as_mut_ptr().cast();
    msg.msg_controllen = control.len() as _;
    let n = unsafe { libc::recvmsg(conn.as_raw_fd(), &mut msg, 0) };
    let mut fds = vec![];
    unsafe {
        let mut cmsg = libc::CMSG_FIRSTHDR(&msg);
        while !cmsg.is_null() {
            if (*cmsg).cmsg_level == libc::SOL_SOCKET && (*cmsg).cmsg_type == libc::SCM_RIGHTS {
                let data = libc::CMSG_DATA(cmsg) as *const i32;
                let count = ((*cmsg).cmsg_len as usize - libc::CMSG_LEN(0) as usize) / 4;
                for i in 0..count {
                    let fd = std::ptr::read_unaligned(data.add(i));
                    libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
                    fds.push(OwnedFd::from_raw_fd(fd));
                }
            }
            cmsg = libc::CMSG_NXTHDR(&msg, cmsg);
        }
    }
    if n < 0 {
        return Err(protocol::FrameError::Io(std::io::Error::last_os_error()));
    }
    let mut got = n as usize;
    while got < header.len() {
        let more = conn
            .read(&mut header[got..])
            .map_err(protocol::FrameError::Io)?;
        if more == 0 {
            return Err(protocol::FrameError::Malformed);
        }
        got += more;
    }
    let value = protocol::recv_body(conn, u32::from_be_bytes(header) as usize)?;
    if fds.len() > 1 {
        return Err(protocol::FrameError::Malformed);
    }
    Ok((value, fds.pop()))
}

fn canonical(path: &Path) -> bool {
    let existing = path.ancestors().find(|a| a.symlink_metadata().is_ok());
    existing.is_some_and(|a| fs::canonicalize(a).is_ok_and(|c| c == a))
}

fn path_list(msg: &Value, key: &str) -> Option<Vec<String>> {
    match msg.get(key) {
        None => Some(vec![]),
        Some(Value::Array(items)) if items.len() <= 16 => items
            .iter()
            .map(|item| {
                let path = item.as_str()?;
                (path.starts_with('/')
                    && path.len() <= 512
                    && path[1..].split('/').all(|c| !["", ".", ".."].contains(&c))
                    && canonical(Path::new(path)))
                .then(|| path.to_string())
            })
            .collect(),
        _ => None,
    }
}

fn nonce() -> String {
    let mut bytes = [0u8; 12];
    unsafe { libc::arc4random_buf(bytes.as_mut_ptr().cast(), bytes.len()) };
    hex::encode(bytes)
}

fn s(ex: &Map<String, Value>, key: &str) -> String {
    ex.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

impl State {
    fn replay(&mut self, body: &Value) -> i64 {
        let kind = body["kind"].as_str().unwrap_or_default();
        let eid = body
            .get("execution")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        match kind {
            "generation" => return body["sup_gen"].as_i64().unwrap_or(0),
            "server" => self.server_gen = body["server_gen"].as_i64().unwrap_or(0),
            "fence" => self.fence = Some(body["reason"].as_str().unwrap_or_default().to_string()),
            "blocked" => self.blocked = true,
            "prepare" => {
                let mut ex = Map::new();
                for key in [
                    "execution",
                    "request",
                    "digest",
                    "nonce",
                    "label",
                    "control",
                    "t0",
                    "deadline_continuous",
                    "deadline_wall",
                    "boot",
                    "directory",
                    "mode",
                    "profile",
                ] {
                    ex.insert(key.into(), body.get(key).cloned().unwrap_or(Value::Null));
                }
                for (key, value) in [
                    ("phase", json!("prepared")),
                    ("version", json!(1)),
                    ("cursor", json!(0)),
                    ("root_pid", Value::Null),
                    ("reason", Value::Null),
                    ("result", Value::Null),
                    ("root_exit", Value::Null),
                    ("durable", json!(true)),
                ] {
                    ex.insert(key.into(), value);
                }
                self.requests.insert(s(&ex, "request"), eid.clone());
                if !self.executions.contains_key(&eid) {
                    self.order.push(eid.clone());
                }
                self.executions.insert(eid, ex);
            }
            _ => {
                let Some(ex) = self.executions.get_mut(&eid) else {
                    return 0;
                };
                if kind == "root_exit" {
                    ex.insert("root_exit".into(), body["code"].clone());
                } else if kind == "cursor" {
                    ex.insert("cursor".into(), body["offset"].clone());
                } else if [
                    "launch", "adopted", "stopping", "stopped", "exited", "unknown",
                ]
                .contains(&kind)
                {
                    let phase = match kind {
                        "launch" => "launched",
                        "adopted" => "running",
                        k => k,
                    };
                    ex.insert("phase".into(), json!(phase));
                    let version = ex["version"].as_i64().unwrap_or(1) + 1;
                    ex.insert("version".into(), json!(version));
                    if kind == "launch" {
                        ex.insert("root_pid".into(), body["root_pid"].clone());
                    }
                    if kind == "stopping" {
                        ex.insert("reason".into(), body["reason"].clone());
                    }
                    if ["stopped", "exited", "unknown"].contains(&kind) {
                        ex.insert(
                            "result".into(),
                            body.get("result").cloned().unwrap_or(json!(kind)),
                        );
                    }
                    if kind == "exited" {
                        ex.insert(
                            "root_exit".into(),
                            body.get("root_exit").cloned().unwrap_or(Value::Null),
                        );
                    }
                }
            }
        }
        0
    }

    fn phase(&self, eid: &str) -> String {
        self.executions
            .get(eid)
            .map(|ex| s(ex, "phase"))
            .unwrap_or_default()
    }

    fn receipt(&self, eid: &str) -> Value {
        let ex = &self.executions[eid];
        let phase = s(ex, "phase");
        let mut r = Map::new();
        for key in [
            "execution",
            "nonce",
            "phase",
            "version",
            "root_pid",
            "result",
            "reason",
            "cursor",
            "directory",
            "root_exit",
            "durable",
        ] {
            r.insert(key.into(), ex.get(key).cloned().unwrap_or(Value::Null));
        }
        r.insert(
            "effects".into(),
            if ["stopped", "unknown", "stopping"].contains(&phase.as_str()) {
                json!("unknown")
            } else {
                Value::Null
            },
        );
        Value::Object(r)
    }
}

impl Sup {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn record(
        self: &Arc<Self>,
        st: &mut State,
        kind: &str,
        fields: Value,
    ) -> Result<Value, JournalError> {
        let wall = wall(&self.cfg.home);
        match st.journal.append(kind, obj(fields), wall, continuous()) {
            Ok(body) => {
                st.replay(&body);
                Ok(body)
            }
            Err(err) => {
                st.blocked = true;
                if !st.journal_stop_started {
                    st.journal_stop_started = true;
                    let sup = Arc::clone(self);
                    thread::spawn(move || sup.stop_all("journal-failure"));
                }
                Err(err)
            }
        }
    }

    fn safe_record(self: &Arc<Self>, st: &mut State, kind: &str, fields: Value) {
        if self.record(st, kind, fields).is_err() {
            st.blocked = true;
        }
    }

    fn stop_all(self: &Arc<Self>, reason: &str) {
        let mut st = self.lock();
        let targets: Vec<String> = st
            .order
            .iter()
            .filter(|e| ["launched", "running"].contains(&st.phase(e).as_str()))
            .cloned()
            .collect();
        for eid in targets {
            self.begin_stop(&mut st, &eid, reason, false);
        }
    }

    fn scanner_trusted(&self) -> bool {
        match &self.cfg.scan_sha256 {
            None => true,
            Some(pin) => sha256_file(&self.cfg.scan).as_deref() == Some(pin.as_str()),
        }
    }

    fn preflight(&self, st: &State, text: &str) -> Option<String> {
        let executable = |p: &Path| {
            fs::metadata(p)
                .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
                .unwrap_or(false)
        };
        if !executable(&st.actor)
            || !executable(&self.cfg.scan)
            || !executable(Path::new(SANDBOX_EXEC))
        {
            return Some("helper-missing".into());
        }
        if !self.scanner_trusted() {
            return Some("scanner-mismatch".into());
        }
        let check = self.cfg.home.join("profiles/preflight.sb");
        if fs::write(
            &check,
            text.replace(
                "org.rushdino.validation.label.",
                "org.rushdino.validation.preflight.",
            ),
        )
        .is_err()
        {
            return Some("profile-write-failed".into());
        }
        let out = Command::new(SANDBOX_EXEC)
            .arg("-f")
            .arg(&check)
            .arg("/usr/bin/true")
            .output();
        match out {
            Ok(o) if o.status.success() => None,
            Ok(o) => Some(format!(
                "profile-invalid: {}",
                String::from_utf8_lossy(&o.stderr).trim()
            )),
            Err(e) => Some(format!("profile-check-failed: {e}")),
        }
    }

    fn members(&self, ex: &Map<String, Value>) -> Option<usize> {
        if !self.scanner_trusted() {
            return None;
        }
        let out = Command::new(&self.cfg.scan)
            .args([s(ex, "label"), s(ex, "control"), "all".into()])
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        Some(
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                .filter(|row| row.get("class").and_then(Value::as_str) == Some("member"))
                .count(),
        )
    }

    fn launcher_alive(&self, ex: &Map<String, Value>) -> bool {
        Command::new("/bin/ps")
            .args(["-axo", "pid=,args="])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).contains(&s(ex, "profile")))
            .unwrap_or(false)
    }

    fn recover(self: &Arc<Self>) {
        let mut st = self.lock();
        let ids = st.order.clone();
        for eid in ids {
            let phase = st.phase(&eid);
            if !ACTIVE.contains(&phase.as_str()) {
                continue;
            }
            let ex = st.executions[&eid].clone();
            if s(&ex, "boot") != self.cfg.boot {
                let _ = self.record(
                    &mut st,
                    "stopped",
                    json!({"execution": eid, "result": "unconfirmed", "reason": "stale-boot"}),
                );
                let _ = self.record(&mut st, "blocked", json!({"reason": "stale-boot"}));
                continue;
            }
            if phase == "stopping" {
                let reason = s(&ex, "reason");
                self.begin_stop(&mut st, &eid, &reason, true);
                continue;
            }
            match self.members(&ex) {
                None => log("recovery-scan-failed", json!({"execution": eid})),
                Some(n) if n > 0 => {
                    let gen = st.generation;
                    let _ = self.record(
                        &mut st,
                        "adopted",
                        json!({"execution": eid, "sup_gen": gen, "members": n}),
                    );
                    if continuous() >= ex["deadline_continuous"].as_f64().unwrap_or(f64::MAX) {
                        self.begin_stop(&mut st, &eid, "deadline", false);
                    }
                }
                Some(_) if self.launcher_alive(&ex) => {
                    log("recovery-launcher-pending", json!({"execution": eid}))
                }
                Some(_) if phase == "prepared" => {
                    let _ = self.record(
                        &mut st,
                        "unknown",
                        json!({"execution": eid, "result": "unknown"}),
                    );
                }
                Some(_) => {
                    let _ = self.record(
                        &mut st,
                        "exited",
                        json!({"execution": eid, "result": "exited"}),
                    );
                }
            }
        }
    }

    fn start(self: &Arc<Self>, msg: &Value, task_fd: Option<OwnedFd>) -> Value {
        let mut st = self.lock();
        if st.fence.is_some() || st.blocked {
            return json!({"error": "fenced", "fence": st.fence, "blocked": st.blocked});
        }
        let request = msg["request"].as_str().unwrap_or_default().to_string();
        let digest = msg["digest"].as_str().unwrap_or_default().to_string();
        if let Some(eid) = st.requests.get(&request).cloned() {
            if s(&st.executions[&eid], "digest") != digest {
                return json!({"error": "conflict"});
            }
            return json!({"receipt": st.receipt(&eid), "duplicate": true});
        }
        let args: Vec<String> = match msg.get("args") {
            None => vec![],
            Some(Value::Array(items))
                if items.len() <= 64
                    && items
                        .iter()
                        .all(|a| a.as_str().is_some_and(|x| x.len() <= 512)) =>
            {
                items
                    .iter()
                    .map(|a| a.as_str().unwrap().to_string())
                    .collect()
            }
            _ => return json!({"error": "invalid-args"}),
        };
        let Some(deadline_s) = msg["deadline_s"].as_f64() else {
            return json!({"error": "invalid-deadline"});
        };
        let (Some(reads), Some(writes), Some(protected)) = (
            path_list(msg, "read_paths"),
            path_list(msg, "write_paths"),
            path_list(msg, "protected_paths"),
        ) else {
            return json!({"error": "invalid-paths"});
        };
        if reads
            .iter()
            .chain(&writes)
            .any(|p| overlaps(Path::new(p), &self.cfg.home))
        {
            return json!({"error": "invalid-paths", "detail": "protected-grant"});
        }
        let Ok(port) = grant_port(msg) else {
            return json!({"error": "invalid-grant"});
        };
        let Some(mut ports) = port_list(msg) else {
            return json!({"error": "invalid-ports"});
        };
        ports.extend(port);
        let protected: Vec<String> = protected
            .into_iter()
            .chain(
                reads
                    .iter()
                    .chain(&writes)
                    .flat_map(|g| PROTECTED.map(|name| format!("{g}/{name}"))),
            )
            .collect();
        let Some(env) = env_map(msg) else {
            return json!({"error": "invalid-env"});
        };
        let wants_task = msg.get("task_channel").and_then(Value::as_bool) == Some(true);
        if wants_task != task_fd.is_some() {
            return json!({"error": "invalid-task-channel"});
        }
        let policy = Policy {
            reads,
            writes,
            protected,
            ports,
        };
        let mode = msg["mode"].as_str().unwrap_or_default().to_string();
        let home = &self.cfg.home;
        let nonce = nonce();
        let directory = home.join("domains").join(&nonce);
        if fs::create_dir_all(&directory).is_err()
            || fs::create_dir_all(home.join("profiles")).is_err()
        {
            return json!({"error": "sandbox_unavailable", "detail": "setup"});
        }
        let prof = home.join("profiles").join(format!("{nonce}.sb"));
        let label = format!("org.rushdino.validation.label.{nonce}");
        let control = format!("org.rushdino.validation.control.{nonce}");
        let mut text = profile(&st.actor, &directory, &label, &policy);
        if home.join("faults/supervisor-bad-profile").exists() {
            text.push_str("(allow this-is-not-an-operation)\n");
        }
        if home.join("faults/supervisor-missing-actor").exists() {
            st.actor = PathBuf::from(format!("{}.missing", st.actor.display()));
        }
        if fs::write(&prof, &text).is_err() {
            return json!({"error": "sandbox_unavailable", "detail": "profile-write-failed"});
        }
        if let Some(detail) = self.preflight(&st, &text) {
            log("sandbox-unavailable", json!({"detail": detail}));
            return json!({"error": "sandbox_unavailable", "detail": detail});
        }
        let now = continuous();
        let wall_now = wall(home);
        fault(home, "supervisor-before-prepare");
        let eid = format!("ex-{}", &nonce[..8]);
        if let Err(e) = self.record(&mut st, "prepare", json!({
            "execution": eid, "request": request, "digest": digest, "nonce": nonce, "label": label,
            "control": control, "t0": wall_now as i64, "deadline_continuous": now + deadline_s,
            "deadline_wall": wall_now + deadline_s, "boot": self.cfg.boot, "directory": directory.display().to_string(),
            "mode": mode, "profile": prof.display().to_string(),
            "profile_sha256": hex::encode(Sha256::digest(text.as_bytes())), "read_paths": policy.reads,
            "write_paths": policy.writes, "protected_paths": policy.protected, "loopback_ports": policy.ports,
            "env_names": env.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>(),
            "task_channel": wants_task})) {
            return json!({"error": "journal_unavailable", "detail": e.0});
        }
        fault(home, "supervisor-after-prepare");
        let open = |name: &str| {
            OpenOptions::new()
                .append(true)
                .create(true)
                .mode(0o600)
                .open(directory.join(name))
        };
        let spawned = open("stdout").and_then(|out| {
            let err = open("stderr")?;
            let mut cmd = Command::new(SANDBOX_EXEC);
            cmd.arg("-f")
                .arg(&prof)
                .arg(&st.actor)
                .arg(&mode)
                .arg(&directory)
                .args(&args)
                .stdin(Stdio::null())
                .stdout(out)
                .stderr(err)
                .current_dir(&directory)
                .env_clear()
                .env("PATH", "/usr/bin:/bin")
                .env("HOME", &directory)
                .env("TMPDIR", format!("{}/", directory.display()))
                .envs(env.iter().map(|(k, v)| (k, v)));
            let task = task_fd.as_ref().map(|fd| fd.as_raw_fd());
            unsafe {
                cmd.pre_exec(move || {
                    libc::setsid();
                    if let Some(fd) = task {
                        let placed = if fd == 3 {
                            libc::fcntl(3, libc::F_SETFD, 0)
                        } else {
                            libc::dup2(fd, 3)
                        };
                        if placed < 0 {
                            return Err(std::io::Error::last_os_error());
                        }
                    }
                    Ok(())
                });
            }
            cmd.spawn()
        });
        let child = match spawned {
            Ok(child) => child,
            Err(e) => {
                let _ = self.record(
                    &mut st,
                    "unknown",
                    json!({"execution": eid, "result": "launch-failed", "detail": e.to_string()}),
                );
                return json!({"error": "sandbox_unavailable", "detail": e.to_string()});
            }
        };
        let pid = child.id();
        st.procs.insert(eid.clone(), child);
        fault(home, "supervisor-after-spawn");
        if self
            .record(
                &mut st,
                "launch",
                json!({"execution": eid, "root_pid": pid}),
            )
            .is_err()
        {
            self.begin_stop(&mut st, &eid, "journal-failure", false);
            return json!({"error": "journal_unavailable", "receipt": st.receipt(&eid)});
        }
        fault(home, "supervisor-after-launch");
        json!({"receipt": st.receipt(&eid)})
    }

    fn begin_stop(
        self: &Arc<Self>,
        st: &mut State,
        eid: &str,
        reason: &str,
        resumed: bool,
    ) -> bool {
        let phase = st.phase(eid);
        if TERMINAL.contains(&phase.as_str()) || (phase == "stopping" && !resumed) {
            return false;
        }
        let requested = wall(&self.cfg.home);
        if !resumed
            && self
                .record(st, "stopping", json!({"execution": eid, "reason": reason}))
                .is_err()
        {
            if let Some(ex) = st.executions.get_mut(eid) {
                ex.insert("phase".into(), json!("stopping"));
                ex.insert("reason".into(), json!(reason));
            }
        }
        let sup = Arc::clone(self);
        let (eid, reason) = (eid.to_string(), reason.to_string());
        let ex = st.executions[&eid].clone();
        thread::spawn(move || sup.stop_domain(&eid, &ex, &reason, requested));
        true
    }

    fn stop_domain(
        self: &Arc<Self>,
        eid: &str,
        ex: &Map<String, Value>,
        reason: &str,
        requested: f64,
    ) {
        let started = Instant::now();
        let faults = self.cfg.home.join("faults");
        let mut scan = self.cfg.scan.clone();
        if faults.join("supervisor-scanner-missing").exists() {
            scan = PathBuf::from(format!("{}.missing", scan.display()));
        }
        let t0 = ex["t0"].as_i64().unwrap_or(0).to_string();
        let output = if faults.join("supervisor-scanner-unconfirmed").exists() {
            Command::new("/bin/sh")
                .args([
                    "-c",
                    "echo '{\"stop\":\"unconfirmed\",\"uncertain\":1,\"injected\":true}'; exit 1",
                ])
                .output()
        } else if !self.scanner_trusted() {
            Err(std::io::Error::other("scanner-mismatch"))
        } else {
            Command::new(&scan)
                .args([s(ex, "label"), s(ex, "control"), "stop".into(), t0])
                .output()
        };
        let summary = match output {
            Ok(o) => String::from_utf8_lossy(&o.stdout)
                .lines()
                .rev()
                .find(|l| l.contains("\"stop\""))
                .and_then(|l| serde_json::from_str::<Value>(l).ok())
                .unwrap_or(json!({})),
            Err(e) => json!({"error": e.to_string()}),
        };
        let result = summary
            .get("stop")
            .and_then(Value::as_str)
            .unwrap_or("unconfirmed")
            .to_string();
        let mut st = self.lock();
        let recorded = self
            .record(
                &mut st,
                "stopped",
                json!({
            "execution": eid, "result": result, "reason": reason, "requested_wall": requested,
            "elapsed": started.elapsed().as_secs_f64(), "scanner": summary}),
            )
            .and_then(|_| {
                if result != "confirmed_stopped" {
                    self.record(&mut st, "blocked", json!({"reason": "unconfirmed-cleanup"}))
                } else {
                    Ok(Value::Null)
                }
            });
        if recorded.is_err() {
            if let Some(ex) = st.executions.get_mut(eid) {
                ex.insert("phase".into(), json!("stopped"));
                ex.insert("result".into(), json!("unconfirmed"));
                ex.insert("durable".into(), json!(false));
            }
            st.blocked = true;
        }
    }

    fn observe(
        self: &Arc<Self>,
        st: &mut State,
        eid: &str,
        limit: u64,
    ) -> Result<Value, JournalError> {
        let ex = st.executions[eid].clone();
        let cursor = ex["cursor"].as_u64().unwrap_or(0);
        let mut data = vec![];
        if let Ok(mut file) = fs::File::open(Path::new(&s(&ex, "directory")).join("stdout")) {
            let _ = file.seek(SeekFrom::Start(cursor));
            let _ = file.take(limit.min(OUTPUT_CHUNK)).read_to_end(&mut data);
        }
        if !data.is_empty() {
            self.record(
                st,
                "cursor",
                json!({"execution": eid, "offset": cursor + data.len() as u64}),
            )?;
        }
        let now = st.executions[eid]["cursor"].as_u64().unwrap_or(0);
        Ok(
            json!({"offset": now - data.len() as u64, "data": String::from_utf8_lossy(&data), "cursor": now}),
        )
    }

    fn monitor(self: &Arc<Self>) {
        loop {
            thread::sleep(MONITOR);
            let marker = self.cfg.home.join("faults/supervisor-fsize");
            if marker.exists() {
                let _ = fs::remove_file(&marker);
                let size = fs::metadata(self.cfg.home.join("journal.jsonl"))
                    .map(|m| m.len())
                    .unwrap_or(0);
                let limit = libc::rlimit {
                    rlim_cur: size,
                    rlim_max: libc::RLIM_INFINITY,
                };
                unsafe { libc::setrlimit(libc::RLIMIT_FSIZE, &limit) };
                log("journal-fsize-limited", json!({"bytes": size}));
            }
            let (running, pending) = {
                let mut st = self.lock();
                if let Some(last) = st.last_heartbeat {
                    if !st.absent && continuous() - last > HEARTBEAT_ABSENT_SECONDS {
                        st.absent = true;
                        let gen = st.server_gen;
                        self.safe_record(
                            &mut st,
                            "server_absent",
                            json!({"server_gen": gen, "since_last_heartbeat": continuous() - last}),
                        );
                    }
                }
                let running: Vec<String> = st
                    .order
                    .iter()
                    .filter(|e| ["launched", "running"].contains(&st.phase(e).as_str()))
                    .cloned()
                    .collect();
                let pending: Vec<String> = st
                    .order
                    .iter()
                    .filter(|e| st.phase(e) == "prepared" && !st.procs.contains_key(*e))
                    .cloned()
                    .collect();
                (running, pending)
            };
            for eid in pending {
                let ex = self.lock().executions[&eid].clone();
                let members = self.members(&ex);
                let alive = members == Some(0) && self.launcher_alive(&ex);
                let mut st = self.lock();
                if st.phase(&eid) != "prepared" {
                    continue;
                }
                match members {
                    Some(n) if n > 0 => {
                        let gen = st.generation;
                        self.safe_record(
                            &mut st,
                            "adopted",
                            json!({"execution": eid, "sup_gen": gen, "members": n}),
                        );
                    }
                    Some(0) if !alive => self.safe_record(
                        &mut st,
                        "unknown",
                        json!({"execution": eid, "result": "unknown"}),
                    ),
                    _ => {}
                }
            }
            for eid in running {
                let (ex, deadline_passed, exited) = {
                    let mut st = self.lock();
                    let ex = st.executions[&eid].clone();
                    let deadline = ex["deadline_continuous"].as_f64().unwrap_or(f64::MAX);
                    let exited = match st.procs.get_mut(&eid) {
                        Some(child) => child
                            .try_wait()
                            .ok()
                            .flatten()
                            .map(|status| Some(status.code().unwrap_or(-1))),
                        None => Some(None),
                    };
                    (ex, continuous() >= deadline, exited)
                };
                if deadline_passed {
                    let mut st = self.lock();
                    self.begin_stop(&mut st, &eid, "deadline", false);
                    continue;
                }
                let Some(code) = exited else { continue };
                let members = self.members(&ex);
                if members == Some(0) && !self.launcher_alive(&ex) {
                    let mut st = self.lock();
                    if ["launched", "running"].contains(&st.phase(&eid).as_str()) {
                        let root_exit = code
                            .map(Value::from)
                            .unwrap_or_else(|| ex["root_exit"].clone());
                        self.safe_record(
                            &mut st,
                            "exited",
                            json!({"execution": eid, "result": "exited", "root_exit": root_exit}),
                        );
                    }
                } else if let (Some(n), Some(status)) = (members, code) {
                    let mut st = self.lock();
                    if n > 0 && st.executions[&eid]["root_exit"].is_null() {
                        self.safe_record(
                            &mut st,
                            "root_exit",
                            json!({"execution": eid, "code": status, "live_members": n}),
                        );
                    }
                }
            }
        }
    }

    fn dispatch(self: &Arc<Self>, msg: &Value, task_fd: Option<OwnedFd>) -> Value {
        if !verify(&self.cfg.key, msg) {
            return json!({"error": "unauthenticated"});
        }
        if msg.get("task").and_then(Value::as_str) != Some(self.cfg.task.as_str()) {
            return json!({"error": "cross-task"});
        }
        let kind = msg.get("type").and_then(Value::as_str).unwrap_or_default();
        let mut st = self.lock();
        if kind == "hello" {
            let Some(gen) = msg.get("server_gen").and_then(Value::as_i64) else {
                return json!({"error": "stale-generation"});
            };
            if gen <= st.server_gen {
                return json!({"error": "stale-generation"});
            }
            self.safe_record(&mut st, "server", json!({"server_gen": gen}));
            st.last_heartbeat = Some(continuous());
            st.absent = false;
            let protocol = if self
                .cfg
                .home
                .join("faults/helper-protocol-mismatch")
                .exists()
            {
                PROTOCOL + 1
            } else {
                PROTOCOL
            };
            let executions: Vec<Value> = st.order.iter().map(|e| st.receipt(e)).collect();
            return json!({"sup_gen": st.generation, "boot": self.cfg.boot, "executions": executions,
                          "protocol": protocol, "helper": "native"});
        }
        if msg.get("server_gen").and_then(Value::as_i64) != Some(st.server_gen) {
            return json!({"error": "stale-generation"});
        }
        match kind {
            "heartbeat" => {
                st.last_heartbeat = Some(continuous());
                st.absent = false;
                json!({"ok": true, "sup_gen": st.generation})
            }
            "fence" => {
                let reason = msg["reason"].as_str().unwrap_or_default().to_string();
                if st.fence.is_none() {
                    self.safe_record(&mut st, "fence", json!({"reason": reason}));
                }
                let targets: Vec<String> = st
                    .order
                    .iter()
                    .filter(|e| ["launched", "running"].contains(&st.phase(e).as_str()))
                    .cloned()
                    .collect();
                for eid in &targets {
                    self.begin_stop(&mut st, eid, &reason, false);
                }
                json!({"ok": true, "stopping": targets})
            }
            "start" => {
                drop(st);
                self.start(msg, task_fd)
            }
            "recovery_query" => {
                let request = msg["request"].as_str().unwrap_or_default();
                match st.requests.get(request).cloned() {
                    None => json!({"state": "not_started"}),
                    Some(eid) => json!({"state": st.phase(&eid), "receipt": st.receipt(&eid)}),
                }
            }
            _ => {
                let eid = msg
                    .get("execution")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                if !st.executions.contains_key(&eid) {
                    return json!({"error": "unknown-execution"});
                }
                match kind {
                    "status" => {
                        json!({"receipt": st.receipt(&eid), "blocked": st.blocked, "absent": st.absent})
                    }
                    "observe" => {
                        let limit = msg
                            .get("limit")
                            .and_then(Value::as_u64)
                            .unwrap_or(OUTPUT_CHUNK);
                        self.observe(&mut st, &eid, limit).unwrap_or_else(
                            |e| json!({"error": "journal_unavailable", "detail": e.0}),
                        )
                    }
                    "input" => {
                        let phase = st.phase(&eid);
                        if st.fence.is_some()
                            || st.blocked
                            || !["launched", "running"].contains(&phase.as_str())
                        {
                            return json!({"error": "fenced"});
                        }
                        let path = Path::new(&s(&st.executions[&eid], "directory")).join("input");
                        let line = format!("{}\n", msg.get("data").cloned().unwrap_or(Value::Null));
                        let _ = OpenOptions::new()
                            .append(true)
                            .create(true)
                            .open(path)
                            .and_then(|mut f| f.write_all(line.as_bytes()));
                        json!({"ok": true})
                    }
                    "stop" => {
                        let version = st.executions[&eid]["version"].clone();
                        if msg.get("expected_version") != Some(&version) {
                            return json!({"error": "stale-version", "version": version});
                        }
                        let reason = msg["reason"].as_str().unwrap_or_default().to_string();
                        let started = self.begin_stop(&mut st, &eid, &reason, false);
                        json!({"ok": true, "started": started, "receipt": st.receipt(&eid)})
                    }
                    _ => json!({"error": "unknown-type"}),
                }
            }
        }
    }

    fn serve_client(self: &Arc<Self>, mut conn: UnixStream) {
        let _ = conn.set_read_timeout(Some(Duration::from_secs(2)));
        let _ = conn.set_write_timeout(Some(Duration::from_secs(2)));
        let (msg, task_fd) = match recv_with_fd(&mut conn) {
            Ok(received) => received,
            Err(e) => {
                log("rejected-frame", json!({"error": format!("{e:?}")}));
                return;
            }
        };
        let reply = self.dispatch(&msg, task_fd);
        if let Some(error) = reply.get("error") {
            log("rejected", json!({"type": msg.get("type"), "error": error}));
        }
        let mut body = obj(reply);
        body.insert(
            "reply_to".into(),
            msg.get("type").cloned().unwrap_or(Value::Null),
        );
        body.insert("sup_gen".into(), json!(self.lock().generation));
        let _ = send(&mut conn, &seal(&self.cfg.key, body));
    }
}

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (Some(home), Some(task), Some(scan), Some(actor)) = (
        arg(&args, "--home"),
        arg(&args, "--task"),
        arg(&args, "--scan"),
        arg(&args, "--actor"),
    ) else {
        eprintln!("usage: rushdino-supervisor-probe --home DIR --task ID --scan PATH --actor PATH [--scan-sha256 HEX]");
        std::process::exit(2);
    };
    unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_IGN) };
    mark_inherited_cloexec();
    let home = PathBuf::from(home);
    let Ok(key) = fs::read(home.join("supervisor.key")) else {
        std::process::exit(2)
    };
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(home.join("supervisor.lock"));
    let Ok(lock) = lock else {
        std::process::exit(2)
    };
    if unsafe {
        libc::flock(
            std::os::fd::AsRawFd::as_raw_fd(&lock),
            libc::LOCK_EX | libc::LOCK_NB,
        )
    } != 0
    {
        log("already-running", json!({}));
        std::process::exit(3);
    }
    let cfg = Config {
        boot: boot_id(),
        home: home.clone(),
        task,
        scan: PathBuf::from(scan),
        scan_sha256: arg(&args, "--scan-sha256"),
        key: key.clone(),
    };
    let mut journal = Journal::open(home.join("journal.jsonl"), key);
    let mut st = State {
        actor: PathBuf::from(actor),
        journal: Journal::open(PathBuf::new(), vec![]),
        executions: HashMap::new(),
        order: vec![],
        requests: HashMap::new(),
        procs: HashMap::new(),
        server_gen: 0,
        last_heartbeat: None,
        absent: false,
        fence: None,
        blocked: false,
        journal_stop_started: false,
        generation: 0,
    };
    let mut generation = 0;
    for entry in journal.records.clone() {
        generation = generation.max(st.replay(&entry["r"]));
    }
    st.generation = generation + 1;
    let errors = journal.errors.clone();
    let quarantined = if errors.is_empty() {
        None
    } else {
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis();
        journal.quarantine(millis).ok()
    };
    st.journal = journal;
    let sup = Arc::new(Sup {
        cfg,
        state: Mutex::new(st),
    });
    {
        let mut st = sup.lock();
        let gen = st.generation;
        let boot = sup.cfg.boot.clone();
        if sup.record(&mut st, "generation", json!({"sup_gen": gen, "boot": boot, "pid": std::process::id(),
                                                      "journal_errors": errors, "quarantined": quarantined,
                                                      "helper": "native"})).is_err() {
            std::process::exit(4);
        }
        if errors.iter().any(|e| e["reason"] != "torn-tail") {
            let _ = sup.record(&mut st, "blocked", json!({"reason": "journal-corrupt"}));
        }
    }
    sup.recover();
    let path = home.join("control.sock");
    let _ = fs::remove_file(&path);
    let listener = UnixListener::bind(&path).expect("bind");
    let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
    log(
        "ready",
        json!({"sup_gen": sup.lock().generation, "pid": std::process::id(), "helper": "native"}),
    );
    let monitor = Arc::clone(&sup);
    thread::spawn(move || monitor.monitor());
    for conn in listener.incoming().flatten() {
        let sup = Arc::clone(&sup);
        thread::spawn(move || sup.serve_client(conn));
    }
}
