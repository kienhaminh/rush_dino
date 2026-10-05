//! The Supervisor control channel in isolation, against the real binary.
//!
//! Failure modes this guards:
//! - a frame without the task key's MAC, for another task, oversized or
//!   malformed administers a domain or reaches the journal;
//! - an older server generation starts, observes or stops after a newer one
//!   said hello;
//! - a repeated start for one execution prepares or launches twice, or a
//!   changed payload under a used execution ID is accepted;
//! - an invalid policy is journaled or launched instead of refused;
//! - a second Supervisor serves the same home;
//! - a journal that fails verification at startup still admits launches;
//! - an idle Supervisor keeps running.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

use std::{
    io::Write,
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::{Child, Command},
    time::{Duration, Instant},
};

use rushdino_supervisor::protocol::{self, request, seal, PROTOCOL};
use serde_json::{json, Value};

const TASK: &str = "task_control";

struct Home {
    _dir: tempfile::TempDir,
    _work: tempfile::TempDir,
    path: PathBuf,
    work: PathBuf,
    key: Vec<u8>,
}

fn home() -> Home {
    let dir = tempfile::Builder::new()
        .prefix("sv")
        .tempdir_in("/tmp")
        .unwrap();
    let path = dir.path().canonicalize().unwrap();
    let work_dir = tempfile::tempdir_in("/tmp").unwrap();
    let work = work_dir.path().canonicalize().unwrap();
    let key = b"0123456789abcdef0123456789abcdef".to_vec();
    std::fs::write(path.join("supervisor.key"), &key).unwrap();
    Home {
        _dir: dir,
        _work: work_dir,
        path,
        work,
        key,
    }
}

fn spawn(home: &Path, idle: u64) -> Child {
    Command::new(env!("CARGO_BIN_EXE_rushdino-supervisor"))
        .args(["serve", "--home"])
        .arg(home)
        .args(["--task", TASK, "--idle-exit-secs", &idle.to_string()])
        .spawn()
        .expect("spawn supervisor")
}

fn ready(home: &Path) {
    let started = Instant::now();
    while UnixStream::connect(home.join("c")).is_err() {
        assert!(started.elapsed() < Duration::from_secs(5), "never ready");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn ask(home: &Home, body: Value) -> Value {
    request(
        &home.path.join("c"),
        &home.key,
        body,
        Duration::from_secs(5),
        None,
    )
    .expect("reply")
}

fn prepares(home: &Path) -> usize {
    std::fs::read_to_string(home.join("journal.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter(|l| l.contains("\"kind\":\"prepare\""))
        .count()
}

fn profile(work: &Path) -> String {
    format!(
        "(version 1)\n(deny default)\n(allow process-fork)\n(allow process-exec*)\n\
         (allow file-read-metadata)\n(allow file-read* file-map-executable (subpath \"/usr\") \
         (subpath \"/bin\") (subpath \"/System\") (subpath \"/dev\") (subpath \"/private/var/select\"))\n\
         (allow file-read* file-write* (subpath \"{}\"))\n",
        work.display()
    )
}

fn start(home: &Home, generation: i64, execution: &str, digest: &str, policy: &str) -> Value {
    ask(
        home,
        json!({
            "type": "start", "task": TASK, "server_gen": generation,
            "execution": execution, "digest": digest, "domain": format!("{:0>32x}", execution.len()),
            "argv": ["/bin/echo", "hi"], "cwd": home.work, "env": {"PATH": "/usr/bin:/bin"},
            "timeout_ms": 10_000, "output_max": 4096, "profile": policy,
            "policy_sha256": "p", "grant_sha256": "g",
        }),
    )
}

#[test]
fn control_channel_admits_only_the_current_task_generation() {
    let home = home();
    let mut supervisor = spawn(&home.path, 30);
    ready(&home.path);

    let hello = ask(
        &home,
        json!({"type": "hello", "task": TASK, "server_gen": 5}),
    );
    assert_eq!(hello["protocol"], PROTOCOL, "{hello}");
    assert!(hello["helper_sha256"]
        .as_str()
        .is_some_and(|s| s.len() == 64));

    let mut forged = seal(
        &home.key,
        json!({"type": "hello", "task": TASK, "server_gen": 9}),
    );
    forged["server_gen"] = json!(10);
    let mut stream = UnixStream::connect(home.path.join("c")).unwrap();
    protocol::send(&mut stream, &forged).unwrap();
    let reply = protocol::open(&home.key, &protocol::recv(&mut stream).unwrap()).unwrap();
    assert_eq!(reply["error"], "unauthenticated", "{reply}");

    let other = ask(
        &home,
        json!({"type": "hello", "task": "task_other", "server_gen": 6}),
    );
    assert_eq!(other["error"], "cross-task", "{other}");
    let stale = ask(
        &home,
        json!({"type": "hello", "task": TASK, "server_gen": 4}),
    );
    assert_eq!(stale["error"], "stale-generation", "{stale}");
    let stale = start(&home, 4, "exe_stale", "d", &profile(&home.work));
    assert_eq!(stale["error"], "stale-generation", "{stale}");

    let mut oversized = UnixStream::connect(home.path.join("c")).unwrap();
    oversized.write_all(&(1u32 << 30).to_be_bytes()).unwrap();
    drop(oversized);
    let mut malformed = UnixStream::connect(home.path.join("c")).unwrap();
    malformed.write_all(&3u32.to_be_bytes()).unwrap();
    malformed.write_all(b"[1]").unwrap();
    drop(malformed);
    assert_eq!(prepares(&home.path), 0);

    let invalid = start(
        &home,
        5,
        "exe_invalid",
        "d",
        "(version 1)(allow no-such-op)",
    );
    assert_eq!(invalid["error"], "sandbox_unavailable", "{invalid}");
    assert_eq!(
        prepares(&home.path),
        0,
        "an invalid policy is not journaled"
    );

    let first = start(&home, 5, "exe_once", "d1", &profile(&home.work));
    assert_eq!(first["receipt"]["launch"]["outcome"], "launched", "{first}");
    let again = start(&home, 5, "exe_once", "d1", &profile(&home.work));
    assert_eq!(again["receipt"]["domain"], first["receipt"]["domain"]);
    assert_eq!(again["duplicate"], true);
    let changed = start(&home, 5, "exe_once", "d2", &profile(&home.work));
    assert_eq!(changed["error"], "conflict", "{changed}");
    assert_eq!(prepares(&home.path), 1, "one prepare for one execution");

    let second = Command::new(env!("CARGO_BIN_EXE_rushdino-supervisor"))
        .args(["serve", "--home"])
        .arg(&home.path)
        .args(["--task", TASK, "--idle-exit-secs", "30"])
        .status()
        .unwrap();
    assert!(!second.success(), "a second Supervisor served the home");

    supervisor.kill().unwrap();
    supervisor.wait().unwrap();
    std::fs::OpenOptions::new()
        .append(true)
        .open(home.path.join("journal.jsonl"))
        .unwrap()
        .write_all(b"{\"r\":{\"kind\":\"prepare\",\"seq\":99},\"mac\":\"00\"}\n")
        .unwrap();
    let mut restarted = spawn(&home.path, 2);
    ready(&home.path);
    ask(
        &home,
        json!({"type": "hello", "task": TASK, "server_gen": 7}),
    );
    let blocked = start(&home, 7, "exe_after_tamper", "d", &profile(&home.work));
    assert_eq!(blocked["error"], "blocked", "{blocked}");

    let started = Instant::now();
    loop {
        if restarted.try_wait().unwrap().is_some() {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "idle Supervisor kept running"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}
