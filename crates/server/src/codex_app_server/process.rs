use std::{
    fs,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use rushdino_common::{AppError, Result};
use rushdino_security::confinement::{compile, DomainGrant};
use tokio::{
    io::AsyncReadExt,
    process::{Child, ChildStdin, ChildStdout, Command},
    task::JoinHandle,
};

use super::config::{isolated_config, protected_homes, Features};

const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

/// How one caller launches `codex app-server`: its scratch directory prefix, features and
/// the error it reports when the worker cannot start.
pub(crate) struct Launch {
    pub scratch_prefix: &'static str,
    pub features: &'static Features,
    pub unavailable: fn() -> AppError,
}

pub(crate) struct AppServer {
    pub process: Process,
    pub stdin: ChildStdin,
    pub stdout: ChildStdout,
    /// Canonical scratch root, the worker's only writable tree.
    pub scratch: PathBuf,
}

/// Starts `binary app-server --stdio` under Seatbelt with an isolated home and config.
pub(crate) async fn launch(binary: &Path, launch: &Launch) -> Result<AppServer> {
    let unavailable = launch.unavailable;
    if !Path::new(SANDBOX_EXEC).is_file() {
        return Err(unavailable());
    }
    let binary = binary.canonicalize().map_err(|_| unavailable())?;
    if !binary.is_file() {
        return Err(unavailable());
    }
    let binary_dir = binary.parent().ok_or_else(unavailable)?.to_path_buf();
    let scratch_guard = tempfile::Builder::new()
        .prefix(launch.scratch_prefix)
        .tempdir()
        .map_err(|_| unavailable())?;
    let scratch = scratch_guard
        .path()
        .canonicalize()
        .map_err(|_| unavailable())?;
    let home = scratch.join("home");
    let codex_home = scratch.join("codex-home");
    let tmp = scratch.join("tmp");
    for path in [&home, &codex_home, &tmp] {
        fs::create_dir(path).map_err(|_| unavailable())?;
    }
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(codex_home.join("config.toml"))
        .and_then(|mut file| {
            std::io::Write::write_all(&mut file, isolated_config(launch.features).as_bytes())
        })
        .map_err(|_| unavailable())?;

    let protected = protected_homes();
    if protected.iter().any(|path| scratch.starts_with(path)) {
        return Err(unavailable());
    }
    let ca_bundle = Path::new("/private/etc/ssl/cert.pem")
        .canonicalize()
        .map_err(|_| unavailable())?;
    let mut read_roots = vec![binary.clone(), ca_bundle.clone()];
    if let Ok(path) = Path::new("/Library/Developer/CommandLineTools").canonicalize() {
        read_roots.push(path);
    }
    if read_roots
        .iter()
        .any(|root| protected.iter().any(|path| root.starts_with(path)))
    {
        return Err(unavailable());
    }
    let grant = DomainGrant {
        workspace: scratch.clone(),
        scratch: scratch.clone(),
        read_roots,
        protected,
        outputs: None,
    };
    let mut profile = compile(&grant).map_err(|_| unavailable())?.profile;
    profile.push_str(
        "(allow network-outbound (remote tcp \"*:443\"))\n\
         (allow network-outbound (literal \"/private/var/run/mDNSResponder\"))\n\
         (allow mach-lookup\n\
           (global-name \"com.apple.mDNSResponder\")\n\
           (global-name \"com.apple.cfprefsd.daemon\")\n\
           (global-name \"com.apple.cfprefsd.agent\")\n\
           (local-name \"com.apple.cfprefsd.agent\"))\n\
         (allow user-preference-read (preference-domain \"com.openai.codex\"))\n\
         (allow ipc-posix-shm-read* (ipc-posix-name-prefix \"apple.cfprefs.\"))\n",
    );
    let search_path = format!("{}:/usr/bin:/bin:/usr/sbin:/sbin", binary_dir.display());
    let mut command = Command::new(SANDBOX_EXEC);
    command
        .arg("-p")
        .arg(profile)
        .arg(&binary)
        .arg("app-server")
        .arg("--stdio")
        .current_dir(&scratch)
        .env_clear()
        .env("PATH", search_path)
        .env("HOME", &home)
        .env("CODEX_HOME", &codex_home)
        .env("TMPDIR", &tmp)
        .env("LANG", "en_US.UTF-8")
        .env("LC_ALL", "en_US.UTF-8")
        .env("NO_COLOR", "1")
        .env("SSL_CERT_FILE", &ca_bundle)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .process_group(0);
    let mut child = command.spawn().map_err(|_| unavailable())?;
    let group = ProcessGroup(child.id().map(|pid| pid as libc::pid_t));
    let (Some(stdin), Some(stdout), Some(stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        group.kill();
        let _ = child.kill().await;
        let _ = child.wait().await;
        return Err(unavailable());
    };
    let stderr_drain = tokio::spawn(async move {
        let mut stderr = stderr;
        let mut buffer = [0; 8192];
        while stderr.read(&mut buffer).await.is_ok_and(|read| read > 0) {}
    });
    Ok(AppServer {
        process: Process {
            child,
            group,
            stderr_drain,
            _scratch: scratch_guard,
        },
        stdin,
        stdout,
        scratch,
    })
}

/// The running worker; dropping it kills its process group and removes its scratch tree.
pub(crate) struct Process {
    child: Child,
    group: ProcessGroup,
    stderr_drain: JoinHandle<()>,
    _scratch: tempfile::TempDir,
}

impl Drop for Process {
    fn drop(&mut self) {
        self.group.kill();
    }
}

impl Process {
    pub(crate) async fn stop(&mut self) {
        self.group.kill();
        match tokio::time::timeout(Duration::from_secs(5), self.child.wait()).await {
            Ok(Ok(_)) => {}
            _ => {
                let _ = self.child.kill().await;
                let _ = self.child.wait().await;
            }
        }
        if tokio::time::timeout(Duration::from_secs(2), &mut self.stderr_drain)
            .await
            .is_err()
        {
            self.stderr_drain.abort();
        }
    }
}

struct ProcessGroup(Option<libc::pid_t>);

impl ProcessGroup {
    fn kill(&self) {
        if let Some(pid) = self.0 {
            // SAFETY: the process was started as the leader of this group.
            unsafe { libc::killpg(pid, libc::SIGKILL) };
        }
    }
}

impl Drop for ProcessGroup {
    fn drop(&mut self) {
        self.kill();
    }
}
