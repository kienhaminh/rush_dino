//! Launching an execution: the policy probe, the drainer and the trampoline or script worker.
use std::{
    fs::{self, File, OpenOptions},
    io::Read,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::{fs::OpenOptionsExt, process::CommandExt},
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Arc,
    thread,
};

use rushdino_security::confinement::sbpl_string;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::{journal::now_ms, label::Label};

use super::{input::writer, Execution, Output, Phase, State, Supervisor};

const MAX_ARGV: usize = 1024;

impl Supervisor {
    pub(super) fn start(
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
        let (Ok(label), Some(Ok(home))) = (
            sbpl_string(&Label::name(&request.domain)),
            self.options.home.to_str().map(sbpl_string),
        ) else {
            return json!({"error": "sandbox_unavailable", "detail": "policy quoting"});
        };
        let profile = format!(
            "{}\n(allow mach-lookup (global-name {label}))\n(deny file-read* file-write* (subpath {home}))\n",
            request.profile,
        );
        let policy = dir.join("policy.sb");
        if fs::write(&policy, &profile).is_err() {
            return json!({"error": "sandbox_unavailable", "detail": "policy write"});
        }
        if let Err(detail) = self.probe_policy(&policy) {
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
            "deadlineMs": (!request.service).then(|| now_ms() + request.timeout_ms),
            "service": request.service,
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
            service: request.service,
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

    fn probe_policy(&self, policy: &Path) -> Result<(), String> {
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
            .args(request.service.then_some("keep"))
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
        command.env_clear().envs(&request.env);
        #[cfg(all(target_os = "linux", feature = "test-backend"))]
        command.env(crate::label::MARKER, &request.domain);
        let spawned = command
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
    /// A long-lived service: no deadline, and output past the bound is discarded rather than
    /// stopping it.
    service: bool,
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
        let service = message["service"].as_bool().unwrap_or(false);
        let launch = Self {
            domain,
            argv,
            cwd,
            env,
            timeout_ms: if service {
                0
            } else {
                message["timeout_ms"].as_u64().filter(|t| *t > 0)?
            },
            output_max: message["output_max"].as_u64().filter(|m| *m > 0)?,
            profile: message["profile"].as_str()?.to_owned(),
            session: message["session"].as_bool().unwrap_or(false),
            script: message["script"].as_bool().unwrap_or(false),
            service,
        };
        let valid = launch.argv.is_empty() == launch.script
            && !(launch.script && launch.session)
            && !(launch.service && (launch.script || launch.session))
            && launch.argv.len() <= MAX_ARGV
            && launch.argv.iter().all(|a| !a.contains('\0'))
            && launch.cwd.is_absolute()
            && hex_id(&launch.domain);
        valid.then_some(launch)
    }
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

fn hex_id(value: &str) -> bool {
    value.len() == 32 && value.bytes().all(|b| b.is_ascii_hexdigit())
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
