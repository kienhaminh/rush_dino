use super::WorkspaceError;
use std::{
    ffi::OsStr,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread::JoinHandle,
    time::Duration,
};

pub(super) const MAX_SMALL_OUTPUT: usize = 32 * 1024 * 1024;
const GIT_COMMAND_TIMEOUT: Duration = Duration::from_secs(120);

struct Deadline {
    cancelled: Arc<AtomicBool>,
    timed_out: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Deadline {
    fn start(child: &Child) -> Self {
        let cancelled = Arc::new(AtomicBool::new(false));
        let timed_out = Arc::new(AtomicBool::new(false));
        let cancelled_for_thread = Arc::clone(&cancelled);
        let timed_out_for_thread = Arc::clone(&timed_out);
        let pid = child.id();
        let thread = std::thread::spawn(move || {
            let ticks = (GIT_COMMAND_TIMEOUT.as_millis() / 20).max(1);
            for _ in 0..ticks {
                if cancelled_for_thread.load(Ordering::Acquire) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            if !cancelled_for_thread.load(Ordering::Acquire) {
                timed_out_for_thread.store(true, Ordering::Release);
                #[cfg(unix)]
                unsafe {
                    libc::kill(pid as libc::pid_t, libc::SIGKILL);
                }
            }
        });
        Self {
            cancelled,
            timed_out,
            thread: Some(thread),
        }
    }

    fn finish(&mut self) -> bool {
        self.cancelled.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        self.timed_out.load(Ordering::Acquire)
    }
}

impl Drop for Deadline {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

pub(super) struct Git {
    cwd: PathBuf,
    index: Option<PathBuf>,
}

impl Git {
    pub(super) fn new(cwd: &Path) -> Self {
        Self {
            cwd: cwd.to_path_buf(),
            index: None,
        }
    }

    pub(super) fn with_index(cwd: &Path, index: &Path) -> Self {
        Self {
            cwd: cwd.to_path_buf(),
            index: Some(index.to_path_buf()),
        }
    }

    fn command(&self, args: &[&OsStr]) -> Command {
        let mut command = Command::new("git");
        command
            .current_dir(&self.cwd)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", std::env::temp_dir())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", null_device())
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .env("GIT_LFS_SKIP_SMUDGE", "1")
            .env("LC_ALL", "C")
            .arg("-c")
            .arg(format!("core.hooksPath={}", null_device()))
            .arg("-c")
            .arg("core.fsmonitor=false")
            .arg("-c")
            .arg("credential.helper=");
        command
            .arg("-c")
            .arg("protocol.allow=never")
            .arg("-c")
            .arg("diff.external=");
        if let Some(index) = &self.index {
            command.env("GIT_INDEX_FILE", index);
        }
        command.args(args);
        command
    }

    pub(super) fn capture(
        &self,
        args: &[&OsStr],
        operation: &'static str,
        max_bytes: usize,
    ) -> Result<Vec<u8>, WorkspaceError> {
        let mut child = self
            .command(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .stdin(Stdio::null())
            .spawn()
            .map_err(|_| WorkspaceError::GitUnavailable)?;
        let mut deadline = Deadline::start(&child);
        let stdout = child.stdout.take().ok_or(WorkspaceError::GitUnavailable)?;
        let mut bytes = Vec::with_capacity(max_bytes.min(4096));
        stdout
            .take(max_bytes.saturating_add(1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|_| WorkspaceError::GitFailed(operation))?;
        if bytes.len() > max_bytes {
            let timed_out = deadline.finish();
            terminate(&mut child);
            return Err(if timed_out {
                WorkspaceError::GitTimedOut
            } else {
                WorkspaceError::CandidateTooLarge
            });
        }
        let status = child
            .wait()
            .map_err(|_| WorkspaceError::GitFailed(operation))?;
        if deadline.finish() {
            return Err(WorkspaceError::GitTimedOut);
        }
        if !status.success() {
            return Err(WorkspaceError::GitFailed(operation));
        }
        Ok(bytes)
    }

    pub(super) fn run(
        &self,
        args: &[&OsStr],
        operation: &'static str,
    ) -> Result<(), WorkspaceError> {
        let mut child = self
            .command(args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .stdin(Stdio::null())
            .spawn()
            .map_err(|_| WorkspaceError::GitUnavailable)?;
        let mut deadline = Deadline::start(&child);
        let status = child
            .wait()
            .map_err(|_| WorkspaceError::GitFailed(operation))?;
        if deadline.finish() {
            return Err(WorkspaceError::GitTimedOut);
        }
        if status.success() {
            Ok(())
        } else {
            Err(WorkspaceError::GitFailed(operation))
        }
    }

    pub(super) fn is_ancestor(
        &self,
        ancestor: &str,
        descendant: &str,
    ) -> Result<bool, WorkspaceError> {
        let args = [
            OsStr::new("merge-base"),
            OsStr::new("--is-ancestor"),
            OsStr::new(ancestor),
            OsStr::new(descendant),
        ];
        let mut child = self
            .command(&args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .stdin(Stdio::null())
            .spawn()
            .map_err(|_| WorkspaceError::GitUnavailable)?;
        let mut deadline = Deadline::start(&child);
        let status = child
            .wait()
            .map_err(|_| WorkspaceError::GitFailed("merge-base"))?;
        if deadline.finish() {
            return Err(WorkspaceError::GitTimedOut);
        }
        match status.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(WorkspaceError::GitFailed("merge-base")),
        }
    }

    pub(super) fn stream_object_to_file(
        &self,
        oid: &str,
        path: &Path,
        operation: &'static str,
    ) -> Result<(), WorkspaceError> {
        let oid_arg = OsStr::new(oid);
        let mut child = self
            .command(&[OsStr::new("cat-file"), OsStr::new("blob"), oid_arg])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .stdin(Stdio::null())
            .spawn()
            .map_err(|_| WorkspaceError::GitUnavailable)?;
        let mut deadline = Deadline::start(&child);
        let mut stdout = child.stdout.take().ok_or(WorkspaceError::GitUnavailable)?;
        let mut prefix = [0_u8; 256];
        let mut prefix_len = 0;
        while prefix_len < prefix.len() {
            match stdout.read(&mut prefix[prefix_len..]) {
                Ok(0) => break,
                Ok(length) => prefix_len += length,
                Err(_) => {
                    let _ = deadline.finish();
                    terminate(&mut child);
                    return Err(WorkspaceError::GitFailed(operation));
                }
            }
        }
        if is_lfs_pointer(&prefix[..prefix_len]) {
            let _ = deadline.finish();
            terminate(&mut child);
            return Err(WorkspaceError::LfsPointerUnresolved);
        }
        let mut file = create_private_file(path)?;
        file.write_all(&prefix[..prefix_len])
            .map_err(|_| WorkspaceError::Io("file write"))?;
        io::copy(&mut stdout, &mut file).map_err(|_| WorkspaceError::Io("file write"))?;
        file.sync_all()
            .map_err(|_| WorkspaceError::Io("file sync"))?;
        drop(file);
        let status = child
            .wait()
            .map_err(|_| WorkspaceError::GitFailed(operation))?;
        if deadline.finish() {
            return Err(WorkspaceError::GitTimedOut);
        }
        if status.success() {
            Ok(())
        } else {
            Err(WorkspaceError::GitFailed(operation))
        }
    }

    pub(super) fn hash_file(
        &self,
        path: &Path,
        write_object: bool,
    ) -> Result<String, WorkspaceError> {
        let mut args: Vec<&OsStr> = vec![OsStr::new("hash-object")];
        if write_object {
            args.push(OsStr::new("-w"));
        }
        args.push(OsStr::new("--stdin"));
        let mut child = self
            .command(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| WorkspaceError::GitUnavailable)?;
        let mut deadline = Deadline::start(&child);
        let mut input = child.stdin.take().ok_or(WorkspaceError::GitUnavailable)?;
        let mut file = std::fs::File::open(path).map_err(|_| WorkspaceError::Io("file read"))?;
        if io::copy(&mut file, &mut input).is_err() {
            let _ = deadline.finish();
            terminate(&mut child);
            return Err(WorkspaceError::GitFailed("hash-object"));
        }
        drop(input);
        let output = child
            .wait_with_output()
            .map_err(|_| WorkspaceError::GitFailed("hash-object"))?;
        if deadline.finish() {
            return Err(WorkspaceError::GitTimedOut);
        }
        parse_oid_output(output, "hash-object")
    }

    pub(super) fn hash_bytes(
        &self,
        bytes: &[u8],
        write_object: bool,
    ) -> Result<String, WorkspaceError> {
        let mut args: Vec<&OsStr> = vec![OsStr::new("hash-object")];
        if write_object {
            args.push(OsStr::new("-w"));
        }
        args.push(OsStr::new("--stdin"));
        let mut child = self
            .command(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| WorkspaceError::GitUnavailable)?;
        let mut deadline = Deadline::start(&child);
        if child
            .stdin
            .take()
            .ok_or(WorkspaceError::GitUnavailable)?
            .write_all(bytes)
            .is_err()
        {
            let _ = deadline.finish();
            terminate(&mut child);
            return Err(WorkspaceError::GitFailed("hash-object"));
        }
        let output = child
            .wait_with_output()
            .map_err(|_| WorkspaceError::GitFailed("hash-object"))?;
        if deadline.finish() {
            return Err(WorkspaceError::GitTimedOut);
        }
        parse_oid_output(output, "hash-object")
    }

    pub(super) fn update_index_info(&self, info: &[u8]) -> Result<(), WorkspaceError> {
        let mut child = self
            .command(&[
                OsStr::new("update-index"),
                OsStr::new("-z"),
                OsStr::new("--index-info"),
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| WorkspaceError::GitUnavailable)?;
        let mut deadline = Deadline::start(&child);
        if child
            .stdin
            .take()
            .ok_or(WorkspaceError::GitUnavailable)?
            .write_all(info)
            .is_err()
        {
            let _ = deadline.finish();
            terminate(&mut child);
            return Err(WorkspaceError::GitFailed("update-index"));
        }
        let status = child
            .wait()
            .map_err(|_| WorkspaceError::GitFailed("update-index"))?;
        if deadline.finish() {
            return Err(WorkspaceError::GitTimedOut);
        }
        if status.success() {
            Ok(())
        } else {
            Err(WorkspaceError::GitFailed("update-index"))
        }
    }
}

fn parse_oid_output(output: Output, operation: &'static str) -> Result<String, WorkspaceError> {
    if !output.status.success() {
        return Err(WorkspaceError::GitFailed(operation));
    }
    let oid = std::str::from_utf8(&output.stdout)
        .map_err(|_| WorkspaceError::GitFailed(operation))?
        .trim();
    if !matches!(oid.len(), 40 | 64) || !oid.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(WorkspaceError::GitFailed(operation));
    }
    Ok(oid.to_ascii_lowercase())
}

fn terminate(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

fn is_lfs_pointer(bytes: &[u8]) -> bool {
    bytes.starts_with(b"version https://git-lfs.github.com/spec/v1\n")
        && bytes
            .windows(b"oid sha256:".len())
            .any(|w| w == b"oid sha256:")
        && bytes.windows(b"\nsize ".len()).any(|w| w == b"\nsize ")
}

pub(super) fn create_private_file(path: &Path) -> Result<std::fs::File, WorkspaceError> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .open(path)
        .map_err(|_| WorkspaceError::Io("file create"))
}

pub(super) fn set_private_dir(path: &Path) -> Result<(), WorkspaceError> {
    std::fs::create_dir_all(path).map_err(|_| WorkspaceError::Io("directory create"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
            .map_err(|_| WorkspaceError::Io("directory permissions"))?;
    }
    Ok(())
}

fn null_device() -> &'static str {
    if cfg!(windows) {
        "NUL"
    } else {
        "/dev/null"
    }
}
