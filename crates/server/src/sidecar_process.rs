//! Shared Seatbelt worker confinement helpers (`ConfinedScratch`, `ConfinedProcess`, `ProcessGroup`)
//! and bounded NDJSON line reader (`BoundedJsonLines`) for macOS sidecars.

use std::{
    fs,
    io::Write,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use rushdino_common::{init, AppError, Result};
use rushdino_security::confinement::{compile_with, sandbox_command, Allowances, DomainGrant, SANDBOX_EXEC};
use serde_json::Value;
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::{Child, Command},
};

/// The canonical RushDino homes a confined worker must never reach.
pub(crate) fn protected_homes() -> Vec<PathBuf> {
    let mut protected = Vec::new();
    for candidate in [
        init::canonical_home_dir(),
        std::env::var_os("RUSHDINO_HOME")
            .map(PathBuf::from)
            .unwrap_or_default(),
    ] {
        if candidate.as_os_str().is_empty() {
            continue;
        }
        if let Ok(path) = candidate.canonicalize() {
            if !protected.contains(&path) {
                protected.push(path);
            }
        }
    }
    protected
}

/// Canonical `0o700` scratch directory isolated outside any protected RushDino home.
pub(crate) struct ConfinedScratch {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl ConfinedScratch {
    pub(crate) fn new(prefix: &str, scratch_in: Option<&Path>) -> Result<Self> {
        let mut builder = tempfile::Builder::new();
        builder.prefix(prefix);
        let dir = match scratch_in {
            Some(parent) => builder.tempdir_in(parent)?,
            None => builder.tempdir()?,
        };
        let root = dir.path().canonicalize()?;
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700))?;
        let protected = protected_homes();
        if protected.iter().any(|path| root.starts_with(path)) {
            return Err(AppError::Validation(format!(
                "sidecar scratch directory '{}' overlaps protected home",
                root.display()
            )));
        }
        Ok(Self { _dir: dir, root })
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) fn mkdir(&self, rel: &str) -> Result<PathBuf> {
        let path = self.root.join(rel);
        fs::create_dir_all(&path)?;
        Ok(path)
    }

    /// Creates a new `0o600` file atomically (`O_CREAT | O_EXCL`) before writing secret bytes.
    pub(crate) fn write_secret_file(&self, rel: &str, contents: &[u8]) -> Result<PathBuf> {
        let path = self.root.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
        file.write_all(contents)?;
        Ok(path)
    }
}

/// Owns a spawned child's Unix process group so dropping or stopping kills the group at most once.
pub(crate) struct ProcessGroup(Option<i32>);

impl ProcessGroup {
    pub(crate) fn new(pid: Option<u32>) -> Self {
        Self(pid.map(|id| id as i32))
    }

    pub(crate) fn kill(&mut self) {
        if let Some(pid) = self.0.take() {
            #[cfg(unix)]
            // SAFETY: the process was started as the leader of this process group (`process_group(0)`).
            unsafe {
                libc::killpg(pid, libc::SIGKILL);
            }
        }
    }
}

impl Drop for ProcessGroup {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Confined Seatbelt child process bundled with its process group and scratch directory.
pub(crate) struct ConfinedProcess {
    child: Child,
    group: ProcessGroup,
    scratch: ConfinedScratch,
}

impl Drop for ConfinedProcess {
    fn drop(&mut self) {
        self.group.kill();
    }
}

impl ConfinedProcess {
    pub(crate) fn spawn(
        scratch: ConfinedScratch,
        grant: &DomainGrant,
        allow: &Allowances,
        binary: &Path,
        configure: impl FnOnce(&mut Command),
    ) -> Result<Self> {
        if !Path::new(SANDBOX_EXEC).is_file() {
            return Err(AppError::Agent(format!(
                "sidecar sandbox binary unavailable: {SANDBOX_EXEC}"
            )));
        }
        let compiled = compile_with(grant, allow).map_err(AppError::Agent)?;
        let mut command = Command::from(sandbox_command(&compiled.profile, binary));
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(unix)]
        command.process_group(0);
        configure(&mut command);
        let child = command.spawn()?;
        let group = ProcessGroup::new(child.id());
        Ok(Self {
            child,
            group,
            scratch,
        })
    }

    pub(crate) fn scratch(&self) -> &Path {
        self.scratch.root()
    }

    pub(crate) fn take_stdin(&mut self) -> Option<tokio::process::ChildStdin> {
        self.child.stdin.take()
    }

    pub(crate) fn take_stdout(&mut self) -> Option<tokio::process::ChildStdout> {
        self.child.stdout.take()
    }

    pub(crate) fn take_stderr(&mut self) -> Option<tokio::process::ChildStderr> {
        self.child.stderr.take()
    }

    pub(crate) async fn stop(&mut self) {
        self.group.kill();
        match tokio::time::timeout(Duration::from_secs(5), self.child.wait()).await {
            Ok(Ok(_)) => {}
            _ => {
                let _ = self.child.kill().await;
                let _ = self.child.wait().await;
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LineError {
    Eof,
    LineTooLarge,
    TotalTooLarge,
    InvalidJson,
    Io,
}

/// Bounded asynchronous NDJSON line reader enforcing per-line and optional total stream caps.
pub(crate) struct BoundedJsonLines<R> {
    reader: R,
    chunk: Box<[u8]>,
    pending: Vec<u8>,
    scanned: usize,
    max_line_bytes: usize,
    max_total_bytes: Option<usize>,
    total_bytes: usize,
}

impl<R: AsyncRead + Unpin> BoundedJsonLines<R> {
    pub(crate) fn new(
        reader: R,
        max_line_bytes: usize,
        max_total_bytes: Option<usize>,
    ) -> Self {
        Self {
            reader,
            chunk: vec![0u8; 16 * 1024].into_boxed_slice(),
            pending: Vec::new(),
            scanned: 0,
            max_line_bytes,
            max_total_bytes,
            total_bytes: 0,
        }
    }

    pub(crate) async fn next_value(&mut self) -> std::result::Result<Value, LineError> {
        loop {
            if let Some(end) = self.pending[self.scanned..]
                .iter()
                .position(|byte| *byte == b'\n')
                .map(|end| end + self.scanned)
            {
                if end > self.max_line_bytes {
                    return Err(LineError::LineTooLarge);
                }
                let mut line: Vec<u8> = self.pending.drain(..=end).collect();
                self.scanned = 0;
                line.pop();
                if line.is_empty() {
                    return Err(LineError::InvalidJson);
                }
                return serde_json::from_slice(&line).map_err(|_| LineError::InvalidJson);
            }
            if self.pending.len() > self.max_line_bytes {
                return Err(LineError::LineTooLarge);
            }
            let read = self
                .reader
                .read(&mut self.chunk)
                .await
                .map_err(|_| LineError::Io)?;
            if read == 0 {
                if !self.pending.is_empty() {
                    return Err(LineError::InvalidJson);
                }
                return Err(LineError::Eof);
            }
            if let Some(limit) = self.max_total_bytes {
                self.total_bytes = self.total_bytes.saturating_add(read);
                if self.total_bytes > limit {
                    return Err(LineError::TotalTooLarge);
                }
            }
            let previous = self.pending.len();
            self.pending.extend_from_slice(&self.chunk[..read]);
            self.scanned = previous;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt;

    #[test]
    fn confined_scratch_creates_owner_only_dir_and_atomic_secret_file() {
        let scratch = ConfinedScratch::new("rushdino-sidecar-test-", None).unwrap();
        let dir_mode = fs::metadata(scratch.root()).unwrap().permissions().mode() & 0o777;
        assert_eq!(dir_mode, 0o700);

        let secret = scratch
            .write_secret_file("home/.auth/token", b"top-secret")
            .unwrap();
        let file_mode = fs::metadata(&secret).unwrap().permissions().mode() & 0o777;
        assert_eq!(file_mode, 0o600);
        assert_eq!(fs::read(&secret).unwrap(), b"top-secret");

        // O_CREAT | O_EXCL prevents overwriting or following a pre-existing target.
        assert!(scratch.write_secret_file("home/.auth/token", b"x").is_err());
    }

    #[tokio::test]
    async fn bounded_json_lines_enforces_caps_and_clean_eof() {
        let (mut tx, rx) = tokio::io::duplex(256);
        tx.write_all(b"{\"ok\":1}\n").await.unwrap();
        drop(tx);
        let mut reader = BoundedJsonLines::new(rx, 64, Some(64));
        assert_eq!(reader.next_value().await.unwrap()["ok"], 1);
        assert_eq!(reader.next_value().await.unwrap_err(), LineError::Eof);

        let (mut tx, rx) = tokio::io::duplex(256);
        tx.write_all(b"{\"long\":\"abcdefghij\"}\n").await.unwrap();
        drop(tx);
        let mut reader = BoundedJsonLines::new(rx, 8, None);
        assert_eq!(
            reader.next_value().await.unwrap_err(),
            LineError::LineTooLarge
        );

        let (mut tx, rx) = tokio::io::duplex(256);
        tx.write_all(b"{\"a\":1}\n{\"b\":2}\n").await.unwrap();
        drop(tx);
        let mut reader = BoundedJsonLines::new(rx, 64, Some(10));
        assert_eq!(
            reader.next_value().await.unwrap_err(),
            LineError::TotalTooLarge
        );
    }
}
