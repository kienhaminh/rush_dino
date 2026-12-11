//! A foreground server launched with a parent lifeline (the desktop app's
//! launch) lives only as long as that lifeline stays open.
//!
//! Failure modes this guards:
//! - the parent dies (signal, kill, crash) and its server keeps running as an orphan;
//! - a server started without the lifeline reads its null stdin as a dead parent and exits;
//! - the lifeline watcher holds the process open after a normal SIGTERM stop;
//! - a SIGTERM that lands after the port opens but before serving kills the process uncleanly.
use std::{
    net::TcpStream,
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};

use crate::support;

const LIFELINE_ENV: &str = "RUSHDINO_PARENT_LIFELINE";

struct Launched {
    child: Child,
    _home: tempfile::TempDir,
}

impl Drop for Launched {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn launch(lifeline: bool) -> Launched {
    let home = tempfile::tempdir().expect("temp home");
    let port = support::free_port();
    support::write_home(home.path(), port, "lifeline-secret", None);
    let mut command = Command::new(env!("CARGO_BIN_EXE_rushdino"));
    command
        .env("RUSHDINO_HOME", home.path())
        .env("RUSHDINO_HOST", "127.0.0.1")
        .env("RUSHDINO_PORT", port.to_string())
        .env("RUSHDINO_WEB__HOST", "127.0.0.1")
        .env("RUSHDINO_WEB__PORT", support::free_port().to_string())
        .env_remove(LIFELINE_ENV)
        .args(["start", "--foreground"])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if lifeline {
        command.env(LIFELINE_ENV, "1").stdin(Stdio::piped());
    } else {
        command.stdin(Stdio::null());
    }
    let home_path = home.path().to_path_buf();
    let mut launched = Launched {
        child: command.spawn().expect("spawn rushdino"),
        _home: home,
    };
    wait_listening(&mut launched.child, port, &home_path);
    launched
}

fn wait_listening(child: &mut Child, port: u16, home: &Path) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while TcpStream::connect(("127.0.0.1", port)).is_err() {
        if let Some(status) = child.try_wait().expect("poll rushdino") {
            panic!(
                "rushdino exited before listening ({status}); home {}",
                home.display()
            );
        }
        assert!(
            Instant::now() < deadline,
            "rushdino never listened on {port}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn wait_exit(child: &mut Child, within: Duration) -> Option<ExitStatus> {
    let deadline = Instant::now() + within;
    loop {
        if let Some(status) = child.try_wait().expect("poll rushdino") {
            return Some(status);
        }
        if Instant::now() > deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn closed_lifeline_shuts_the_server_down() {
    let mut server = launch(true);
    drop(server.child.stdin.take());
    let status = wait_exit(&mut server.child, Duration::from_secs(15))
        .expect("server kept running after its lifeline closed");
    assert!(
        status.success(),
        "unclean exit after lifeline closed: {status}"
    );
}

#[test]
fn server_without_lifeline_ignores_closed_stdin() {
    let mut server = launch(false);
    assert!(
        wait_exit(&mut server.child, Duration::from_secs(3)).is_none(),
        "server without a lifeline exited on its null stdin"
    );
}

/// The port opens before the server is ready to serve; a SIGTERM in that window must
/// still take the graceful path instead of the default kill (exit by signal 15).
#[cfg(unix)]
#[test]
fn sigterm_right_after_the_port_opens_stops_the_server_cleanly() {
    for lifeline in [true, false, true, false] {
        let mut server = launch(lifeline);
        let pid = i32::try_from(server.child.id()).expect("pid");
        // SAFETY: signals only the child this test spawned.
        unsafe { libc::kill(pid, libc::SIGTERM) };
        let status = wait_exit(&mut server.child, Duration::from_secs(15))
            .expect("SIGTERM did not stop the server");
        assert!(
            status.success(),
            "unclean exit on SIGTERM (lifeline {lifeline}): {status}"
        );
    }
}
