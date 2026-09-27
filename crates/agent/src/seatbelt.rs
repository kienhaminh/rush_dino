//! Shell commands under a Seatbelt profile that confines file writes to a few
//! roots and denies the network.
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};

use tokio::io::AsyncReadExt;

use rushdino_common::{AppError, Result};

const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

#[derive(Debug, Clone)]
pub struct Confinement {
    /// Canonical roots where writes are allowed.
    pub writable: Vec<PathBuf>,
    /// Canonical roots that cannot be read, unless inside `writable`.
    pub unreadable: Vec<PathBuf>,
}

pub fn available() -> bool {
    cfg!(target_os = "macos") && Path::new(SANDBOX_EXEC).exists()
}

fn quote(path: &Path) -> String {
    format!(
        "\"{}\"",
        path.display()
            .to_string()
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
    )
}

fn profile(confinement: &Confinement) -> String {
    let subpaths = |roots: &[PathBuf]| {
        roots
            .iter()
            .map(|root| format!("(subpath {})", quote(root)))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let mut rules = vec![
        "(version 1)".to_owned(),
        "(deny default)".to_owned(),
        "(allow process-fork)".to_owned(),
        "(allow process-exec*)".to_owned(),
        "(allow signal (target same-sandbox))".to_owned(),
        "(allow sysctl-read)".to_owned(),
        "(allow file-read*)".to_owned(),
    ];
    if !confinement.unreadable.is_empty() {
        rules.push(format!(
            "(deny file-read* {})",
            subpaths(&confinement.unreadable)
        ));
    }
    let writable = subpaths(&confinement.writable);
    rules.push(format!("(allow file-read* {writable})"));
    rules.push(format!("(allow file-write* {writable})"));
    rules.push(
        "(allow file-write-data file-ioctl (literal \"/dev/null\") (literal \"/dev/zero\"))"
            .to_owned(),
    );
    rules.join("\n") + "\n"
}

pub struct Output {
    pub status: String,
    pub stdout: String,
    pub stderr: String,
}

/// Runs `sh -c command` confined, in its own process group; the group is
/// killed once `sh` exits or times out.
pub async fn run(
    command: &str,
    cwd: &Path,
    confinement: &Confinement,
    env: &[(&str, &Path)],
    timeout: Duration,
) -> Result<Output> {
    let mut child = tokio::process::Command::new(SANDBOX_EXEC)
        .arg("-p")
        .arg(profile(confinement))
        .args(["/bin/sh", "-c", command])
        .current_dir(cwd)
        .envs(env.iter().map(|(k, v)| (*k, v.as_os_str())))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| AppError::Agent(format!("sandbox-exec failed: {e}")))?;
    let pgid = child.id().map(|id| id as libc::pid_t);
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    let status = tokio::time::timeout(timeout, child.wait()).await;
    if let Some(pgid) = pgid {
        // SAFETY: signals only the process group created for this command.
        unsafe { libc::killpg(pgid, libc::SIGKILL) };
    }
    let status = match status {
        Ok(status) => status?.to_string(),
        Err(_) => {
            if let Err(error) = child.kill().await {
                tracing::warn!(%error, "confined shell kill failed");
            }
            "timed out".to_owned()
        }
    };
    Ok(Output {
        status,
        stdout: stdout.finish().await,
        stderr: stderr.finish().await,
    })
}

struct Drain {
    buffer: Arc<Mutex<Vec<u8>>>,
    task: tokio::task::JoinHandle<()>,
}

fn drain<R: tokio::io::AsyncRead + Unpin + Send + 'static>(reader: Option<R>) -> Drain {
    let buffer = Arc::new(Mutex::new(Vec::new()));
    let sink = buffer.clone();
    let task = tokio::spawn(async move {
        let Some(mut reader) = reader else { return };
        let mut chunk = [0u8; 8192];
        while let Ok(read) = reader.read(&mut chunk).await {
            if read == 0 {
                break;
            }
            sink.lock()
                .unwrap_or_else(|e| e.into_inner())
                .extend_from_slice(&chunk[..read]);
        }
    });
    Drain { buffer, task }
}

impl Drain {
    /// What was read within two seconds of the command ending.
    async fn finish(self) -> String {
        let mut task = self.task;
        if tokio::time::timeout(Duration::from_secs(2), &mut task)
            .await
            .is_err()
        {
            task.abort();
        }
        let bytes = self.buffer.lock().unwrap_or_else(|e| e.into_inner());
        String::from_utf8_lossy(&bytes).into_owned()
    }
}
