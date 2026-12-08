use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use rushdino_common::{AppError, Result};
use rushdino_security::confinement::{Allowances, DomainGrant, Network};
use tokio::{
    io::AsyncReadExt,
    process::{ChildStdin, ChildStdout},
    task::JoinHandle,
};

use super::config::{isolated_config, Features};
use crate::sidecar_process::{protected_homes, ConfinedProcess, ConfinedScratch};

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
    let binary = binary.canonicalize().map_err(|_| unavailable())?;
    if !binary.is_file() {
        return Err(unavailable());
    }
    let binary_dir = binary.parent().ok_or_else(unavailable)?.to_path_buf();
    #[cfg(feature = "test-support")]
    let scratch_in = launch.scratch_in.as_deref();
    #[cfg(not(feature = "test-support"))]
    let scratch_in: Option<&Path> = None;

    let scratch =
        ConfinedScratch::new(launch.scratch_prefix, scratch_in).map_err(|_| unavailable())?;
    let home = scratch.mkdir("home").map_err(|_| unavailable())?;
    let codex_home = scratch.mkdir("codex-home").map_err(|_| unavailable())?;
    let tmp = scratch.mkdir("tmp").map_err(|_| unavailable())?;
    scratch
        .write_secret_file(
            "codex-home/config.toml",
            isolated_config(launch.features).as_bytes(),
        )
        .map_err(|_| unavailable())?;

    let protected = protected_homes();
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
    let scratch_root = scratch.root().to_path_buf();
    let grant = DomainGrant {
        workspace: scratch_root.clone(),
        scratch: scratch_root.clone(),
        read_roots,
        protected,
        outputs: None,
    };
    let allow = Allowances {
        network: Network::Https,
        preferences: Some(vec!["com.openai.codex".to_owned()]),
        ..Allowances::default()
    };
    let search_path = format!("{}:/usr/bin:/bin:/usr/sbin:/sbin", binary_dir.display());
    let mut process = ConfinedProcess::spawn(scratch, &grant, &allow, &binary, |command| {
        command
            .arg("app-server")
            .arg("--stdio")
            .current_dir(&scratch_root)
            .env_clear()
            .env("PATH", search_path)
            .env("HOME", &home)
            .env("CODEX_HOME", &codex_home)
            .env("TMPDIR", &tmp)
            .env("LANG", "en_US.UTF-8")
            .env("LC_ALL", "en_US.UTF-8")
            .env("NO_COLOR", "1")
            .env("SSL_CERT_FILE", &ca_bundle)
            .stdin(Stdio::piped());
    })
    .map_err(|_| unavailable())?;

    let (Some(stdin), Some(stdout), Some(stderr)) = (
        process.take_stdin(),
        process.take_stdout(),
        process.take_stderr(),
    ) else {
        process.stop().await;
        return Err(unavailable());
    };
    let stderr_drain = tokio::spawn(async move {
        let mut stderr = stderr;
        let mut buffer = [0; 8192];
        while stderr.read(&mut buffer).await.is_ok_and(|read| read > 0) {}
    });
    Ok(AppServer {
        process: Process {
            inner: process,
            stderr_drain,
        },
        stdin,
        stdout,
        scratch: scratch_root,
    })
}

/// The running worker; dropping it kills its process group and removes its scratch tree.
pub(crate) struct Process {
    inner: ConfinedProcess,
    stderr_drain: JoinHandle<()>,
}

impl Process {
    pub(crate) async fn stop(&mut self) {
        self.inner.stop().await;
        if tokio::time::timeout(Duration::from_secs(2), &mut self.stderr_drain)
            .await
            .is_err()
        {
            self.stderr_drain.abort();
        }
    }
}
