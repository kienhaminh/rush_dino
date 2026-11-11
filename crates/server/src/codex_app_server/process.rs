use std::{
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use rushdino_common::{AppError, Result};
use rushdino_security::confinement::{
    compile_with, sandbox_command, Allowances, DomainGrant, Network, SANDBOX_EXEC,
};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use tokio::{
    io::AsyncReadExt,
    process::{Child, ChildStdin, ChildStdout, Command},
    task::JoinHandle,
};

use super::config::{isolated_config, protected_homes, Features};

/// How one caller launches `codex app-server`: its scratch directory prefix, features and
/// the error it reports when the worker cannot start.
pub(crate) struct Launch {
    pub scratch_prefix: &'static str,
    pub features: &'static Features,
    pub unavailable: fn() -> AppError,
    /// Lets a fixture observe only its own worker's scratch tree.
    #[cfg(feature = "test-support")]
    pub scratch_in: Option<PathBuf>,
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
    if cfg!(windows) {
        return Err(unavailable());
    }
    if !Path::new(SANDBOX_EXEC).is_file() {
        return Err(unavailable());
    }
    let binary = binary.canonicalize().map_err(|_| unavailable())?;
    if !binary.is_file() {
        return Err(unavailable());
    }
    let binary_dir = binary.parent().ok_or_else(unavailable)?.to_path_buf();
    let mut scratch_builder = tempfile::Builder::new();
    scratch_builder.prefix(launch.scratch_prefix);
    #[cfg(feature = "test-support")]
    let scratch_guard = match &launch.scratch_in {
        Some(parent) => scratch_builder.tempdir_in(parent),
        None => scratch_builder.tempdir(),
    }
    .map_err(|_| unavailable())?;
    #[cfg(not(feature = "test-support"))]
    let scratch_guard = scratch_builder.tempdir().map_err(|_| unavailable())?;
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
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    options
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
    let allow = Allowances {
        network: Network::Https,
        preferences: Some(vec!["com.openai.codex".to_owned()]),
        ..Allowances::default()
    };
    let profile = compile_with(&grant, &allow)
        .map_err(|_| unavailable())?
        .profile;
    let search_path = format!("{}:/usr/bin:/bin:/usr/sbin:/sbin", binary_dir.display());
    let mut command = Command::from(sandbox_command(&profile, &binary));
    command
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
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    let mut child = command.spawn().map_err(|_| unavailable())?;
    let group = ProcessGroup(child.id());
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

struct ProcessGroup(Option<u32>);

impl ProcessGroup {
    fn kill(&self) {
        #[cfg(unix)]
        if let Some(pid) = self.0 {
            // SAFETY: the process was started as the leader of this group.
            unsafe { libc::killpg(pid as i32, libc::SIGKILL) };
        }
    }
}

impl Drop for ProcessGroup {
    fn drop(&mut self) {
        self.kill();
    }
}
