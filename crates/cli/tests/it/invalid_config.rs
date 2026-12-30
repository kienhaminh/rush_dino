//! A config.toml with an invalid typed value stops the CLI and the server
//! with an error that says how to recover. Writes the outputs to
//! `$CARGO_TARGET_TMPDIR/legacy_config.json`.
//!
//! Failure modes this guards:
//! - an invalid typed value panics instead of returning an error;
//! - the error names the bad key but not how to get a working config;
//! - the server starts anyway on a config it half understood.
use std::{
    path::Path,
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};

use rushdino_common::init;

fn run(home: &Path, args: &[&str]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_rushdino"))
        .env("RUSHDINO_HOME", home)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run rushdino");
    let deadline = Instant::now() + Duration::from_secs(60);
    while child.try_wait().expect("poll rushdino").is_none() {
        if Instant::now() > deadline {
            child.kill().expect("kill rushdino");
            panic!("rushdino {args:?} kept running on a legacy config");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    child.wait_with_output().expect("rushdino output")
}

#[test]
fn invalid_config_fails_with_a_recovery_hint_and_preserves_the_file() {
    let home = tempfile::tempdir().expect("temp home");
    let home = home.path();
    init::ensure_rushdino_dir_at(home).expect("create home");
    let config_path = home.join("config.toml");
    let port = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("free port");
        listener.local_addr().expect("addr").port()
    };
    let config = std::fs::read_to_string(&config_path).expect("read config");
    let legacy = format!(
        "default_profile_id = \"x\"\nport = {port}\n{}\n[agent]\nmax_iterations = \"invalid\"\n",
        config
            .lines()
            .filter(|line| !line.starts_with("port ="))
            .collect::<Vec<_>>()
            .join("\n")
    );
    std::fs::write(&config_path, &legacy).expect("write legacy config");

    let args = ["start", "--foreground"];
    let output = run(home, &args);
    assert_eq!(
        std::fs::read_to_string(&config_path).expect("config retained"),
        legacy
    );
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let transcript = serde_json::json!({
        "args": args,
        "code": output.status.code(),
        "stderr": stderr,
    });
    assert!(
        !output.status.success(),
        "started on a legacy config: {stderr}"
    );
    assert!(!stderr.contains("panicked"), "panicked: {stderr}");
    assert!(stderr.contains("max_iterations"), "{stderr}");
    assert!(
        stderr.contains(&config_path.display().to_string()) && stderr.contains("rushdino init"),
        "gives no way to recover: {stderr}"
    );
    std::fs::write(
        Path::new(env!("CARGO_TARGET_TMPDIR")).join("legacy_config.json"),
        serde_json::to_vec_pretty(&transcript).expect("transcript"),
    )
    .expect("write transcript");
}
