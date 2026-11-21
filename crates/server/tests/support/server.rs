//! An isolated server child process and polling/artifact helpers for E2E tests.
use std::{path::Path, time::Duration};

use serde_json::Value;

use super::signed::Signed;

pub async fn wait_until<T, F, Fut>(what: &str, mut probe: F) -> T
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Option<T>>,
{
    for _ in 0..300 {
        if let Some(value) = probe().await {
            return value;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("timed out waiting for {what}");
}

pub async fn open_db(home: &Path) -> sqlx::SqlitePool {
    rushdino_common::db::init_pool(&home.join("data.db"))
        .await
        .expect("open database")
}

pub fn write_artifact(name: &str, artifact: &Value) {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::write(&path, serde_json::to_string_pretty(artifact).unwrap()).expect("write artifact");
}

pub struct ServerProcess {
    child: tokio::process::Child,
    pub api: Signed,
}

/// Spawns the integration server on an initialized `home` and waits for `/healthz`.
pub async fn start_server(home: &Path, port: u16, secret: &str) -> ServerProcess {
    start_server_with_env(home, port, secret, &[]).await
}

/// Like `start_server`, with `envs` set in the server's environment.
pub async fn start_server_with_env(
    home: &Path,
    port: u16,
    secret: &str,
    envs: &[(&str, &str)],
) -> ServerProcess {
    let command = tokio::process::Command::new(env!("CARGO_BIN_EXE_rushdino-server-it"));
    spawn_server(command, home, port, secret, envs, true).await
}

/// Runs the real production executable, without harness admission overrides.
pub async fn start_production_server_with_env(
    home: &Path,
    port: u16,
    secret: &str,
    envs: &[(&str, &str)],
) -> ServerProcess {
    spawn_server(production_server_command(), home, port, secret, envs, false).await
}

/// The shipped server: `rushdino start --foreground`, from the CLI built next to the test binary.
pub fn production_server_command() -> tokio::process::Command {
    let cli = std::path::Path::new(env!("CARGO_BIN_EXE_rushdino-server-it"))
        .with_file_name(format!("rushdino{}", std::env::consts::EXE_SUFFIX));
    assert!(
        cli.is_file(),
        "build the CLI before running this test: {}",
        cli.display()
    );
    let mut command = tokio::process::Command::new(cli);
    command.args(["start", "--foreground"]);
    command
}

/// Like `start_server`, with the server unable to apply the shell fence and `envs` added to its
/// environment: on macOS it cannot run `sandbox-exec`, on Linux a seccomp filter answers
/// Landlock's system calls with `ENOSYS`, as a kernel without Landlock or a container profile would.
pub async fn start_server_without_shell_fence(
    home: &Path,
    port: u16,
    secret: &str,
    envs: &[(&str, &str)],
) -> ServerProcess {
    #[cfg(target_os = "macos")]
    let command = {
        let mut command =
            tokio::process::Command::new(rushdino_security::confinement::SANDBOX_EXEC);
        command.args([
            "-p",
            "(version 1)(allow default)(deny process-exec* (literal \"/usr/bin/sandbox-exec\"))",
            env!("CARGO_BIN_EXE_rushdino-server-it"),
        ]);
        command
    };
    #[cfg(not(target_os = "macos"))]
    let command = {
        #[allow(unused_mut)]
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_rushdino-server-it"));
        #[cfg(target_os = "linux")]
        // SAFETY: the child only builds a stack array and makes two system calls.
        unsafe {
            use std::os::unix::process::CommandExt;
            command.pre_exec(block_landlock);
        }
        tokio::process::Command::from(command)
    };
    spawn_server(command, home, port, secret, envs, true).await
}

/// Installs a seccomp filter that fails Landlock's three system calls (444 to 446 on every
/// architecture) with `ENOSYS`.
#[cfg(target_os = "linux")]
fn block_landlock() -> std::io::Result<()> {
    const LD_W_ABS: u16 = 0x20;
    const JGE_K: u16 = 0x35;
    const JGT_K: u16 = 0x25;
    const RET_K: u16 = 0x06;
    const RET_ALLOW: u32 = 0x7fff_0000;
    const RET_ERRNO: u32 = 0x0005_0000;
    let op = |code, jt, jf, k| libc::sock_filter { code, jt, jf, k };
    let filter = [
        op(LD_W_ABS, 0, 0, 0),
        op(JGE_K, 0, 2, 444),
        op(JGT_K, 1, 0, 446),
        op(RET_K, 0, 0, RET_ERRNO | libc::ENOSYS as u32),
        op(RET_K, 0, 0, RET_ALLOW),
    ];
    let program = libc::sock_fprog {
        len: filter.len() as u16,
        filter: filter.as_ptr().cast_mut(),
    };
    let (one, zero): (libc::c_ulong, libc::c_ulong) = (1, 0);
    // SAFETY: plain system calls with a filter that outlives them.
    unsafe {
        if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, one, zero, zero, zero) != 0
            || libc::prctl(
                libc::PR_SET_SECCOMP,
                libc::SECCOMP_MODE_FILTER as libc::c_ulong,
                &program as *const libc::sock_fprog,
            ) != 0
        {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(())
}

async fn spawn_server(
    mut command: tokio::process::Command,
    home: &Path,
    port: u16,
    secret: &str,
    envs: &[(&str, &str)],
    seed_migrations: bool,
) -> ServerProcess {
    if seed_migrations && !home.join("data.db").exists() {
        super::test_pool(home).await.close().await;
    }
    rushdino_common::asset_sync::ensure_bundled_core_skills(home).expect("offline bundled skills");
    let manifest_path = home.join("skills/.bundled_manifest.json");
    let mut manifest: Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).expect("bundled skill manifest"))
            .expect("valid bundled skill manifest");
    manifest["version"] = Value::String(env!("CARGO_PKG_VERSION").to_owned());
    std::fs::write(&manifest_path, manifest.to_string())
        .expect("current offline asset installation");
    // A `RUSHDINO_*` variable overrides config, and could point the server at another home's files.
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("RUSHDINO_") {
            command.env_remove(name);
        }
    }
    let child = command
        .env("RUSHDINO_HOME", home)
        .env("RUST_LOG", "warn")
        .envs(envs.iter().copied())
        .kill_on_drop(true)
        .spawn()
        .expect("spawn the server");
    let api = Signed::new(format!("http://127.0.0.1:{port}"), secret);
    wait_until("server to answer /healthz", || async {
        api.healthy().await.then_some(())
    })
    .await;
    ServerProcess { child, api }
}

impl ServerProcess {
    /// Bound graceful shutdown even when a durable approval is still waiting.
    pub async fn stop_for_restart(&mut self) {
        #[cfg(unix)]
        if let Some(pid) = self.child.id() {
            // SAFETY: this is the test-owned child process, not an arbitrary process group.
            assert_eq!(unsafe { libc::kill(pid as i32, libc::SIGTERM) }, 0);
        }
        #[cfg(not(unix))]
        self.child.kill().await.expect("stop test server");
        tokio::time::timeout(Duration::from_secs(10), self.child.wait())
            .await
            .expect("server shutdown is bounded")
            .expect("wait for server");
    }
    /// Kills the server as a crash would, leaving this handle to be replaced.
    pub async fn crash(&mut self) {
        self.child.kill().await.expect("kill server");
    }

    pub async fn kill(mut self) {
        self.child.kill().await.expect("kill server");
    }
}
