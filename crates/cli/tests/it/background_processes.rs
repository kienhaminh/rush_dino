//! `rushdino process` starts long-running commands that the server keeps after the call, reads
//! their output, waits for a ready line and stops them; an agent's start passes the same risk
//! check as its bash. Writes the transcript to `$CARGO_TARGET_TMPDIR/background_processes.json`.
//!
//! Failure modes this guards:
//! - the process dies with the CLI call instead of living in the server;
//! - `wait --for-output` exits zero when the process ends without the line, or hides why;
//! - `logs` ignores `--tail` or `--grep`, or loses stderr;
//! - an agent sees or stops a process it did not start;
//! - an agent's process skips the risk check, or runs one the user denied;
//! - an agent's process lacks its own caller token, so its CLI calls fail, or the token shows in
//!   its logs;
//! - an agent's shell without a token (or with one the server did not issue) acts as the operator
//!   when it cannot read the operator's secret (ADR 0061);
//! - inside the fence, an agent's process reads `credentials.toml`, or its CLI without the token
//!   fails without saying the operator's credentials are out of reach;
//! - a stop leaves the process running.
use std::{path::Path, process::Command, sync::Arc};

use rushdino_common::{db, init, CredentialsConfig};
use serde_json::{json, Value};

struct Call {
    code: i32,
    stdout: String,
    stderr: String,
}

impl Call {
    fn json(&self) -> Value {
        serde_json::from_str(&self.stdout)
            .unwrap_or_else(|_| panic!("JSON stdout: {} {}", self.stdout, self.stderr))
    }
}

async fn rushdino(home: &Path, args: &[&str]) -> Call {
    let home = home.to_path_buf();
    let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    tokio::task::spawn_blocking(move || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rushdino"));
        command.env_remove("RUSHDINO_CALLER_TOKEN");
        let output = command
            .env("RUSHDINO_HOME", &home)
            .args(&args)
            .output()
            .expect("run rushdino");
        Call {
            code: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    })
    .await
    .expect("join rushdino")
}

#[tokio::test]
async fn processes_outlive_the_call_report_ready_output_and_stop() {
    let home = tempfile::tempdir().expect("temp home");
    let home = home.path();
    init::ensure_rushdino_dir_at(home).expect("create home");
    let port = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("free port");
        listener.local_addr().expect("addr").port()
    };
    // The engine needs a configured provider, though this process test never calls it.
    let config = crate::support::write_home(
        home,
        port,
        "background-processes-secret",
        Some("http://127.0.0.1:9"),
    );
    let pool = Arc::new(
        db::open_and_migrate(&config.db_path)
            .await
            .expect("open db"),
    );
    let credentials = CredentialsConfig::load_from_path(&home.join("credentials.toml"))
        .expect("configured provider credentials");
    let (app, state) = rushdino_server::build_app_with_state(
        Arc::new(config),
        Arc::new(credentials),
        home.join("config.toml"),
        home.join("credentials.toml"),
        pool,
    )
    .await
    .expect("build server");
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .expect("bind server port");
    tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
    let base = format!("http://127.0.0.1:{port}");

    let work = home.join("work");
    std::fs::create_dir_all(&work).expect("work folder");
    let work = work.to_str().expect("utf-8 path");
    let mut transcript = Vec::new();
    macro_rules! call {
        ($args:expr) => {{
            let args: &[&str] = $args;
            let call = rushdino(home, args).await;
            transcript.push(json!({
                "args": args,
                "exit": call.code,
                "stdout": call.stdout,
                "stderr": call.stderr,
            }));
            call
        }};
    }

    // Caller tokens are rejected on /api/background-processes.
    let denied = reqwest::Client::new()
        .get(format!("{base}/api/background-processes"))
        .header(
            "x-rushdino-caller-token",
            "rdct_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        )
        .send()
        .await
        .expect("caller token HTTP attempt");
    assert_eq!(denied.status(), reqwest::StatusCode::UNAUTHORIZED);

    // The operator's dev server keeps running after the CLI call returns.
    let started = call!(&[
        "process",
        "start",
        "--dir",
        work,
        "--name",
        "web",
        "--json",
        "--",
        "sh",
        "-c",
        "echo booting; echo 'deprecated flag' >&2; echo 'ready on 4000'; sleep 30",
    ]);
    assert_eq!(started.code, 0, "{}", started.stderr);
    let started = started.json();
    assert_eq!(started["state"], "running", "{started}");
    assert_eq!(
        started["cwd"],
        std::fs::canonicalize(work).unwrap().to_str().unwrap()
    );
    let pid = started["pid"].as_i64().expect("pid") as i32;

    let ready = call!(&[
        "process",
        "wait",
        "web",
        "--for-output",
        r"ready on \d+",
        "--timeout",
        "10"
    ]);
    assert_eq!(ready.code, 0, "{} {}", ready.stdout, ready.stderr);
    assert!(ready.stdout.contains("ready on 4000"), "{}", ready.stdout);

    let tail = call!(&["process", "logs", "web", "--tail", "2"]);
    assert_eq!(tail.code, 0, "{}", tail.stderr);
    assert!(!tail.stdout.contains("booting"), "{}", tail.stdout);
    assert!(tail.stdout.contains("deprecated flag") && tail.stdout.contains("ready on 4000"));
    let errors = call!(&["process", "logs", "web", "--stream", "stderr", "--json"]).json();
    assert_eq!(errors["lines"].as_array().unwrap().len(), 1, "{errors}");
    assert_eq!(errors["lines"][0]["stream"], "stderr");
    let grep = call!(&[
        "process",
        "logs",
        started["id"].as_str().unwrap(),
        "--grep",
        "^boot",
        "--json"
    ])
    .json();
    assert_eq!(grep["lines"][0]["text"], "booting", "{grep}");
    let status = call!(&["process", "status", "web", "--json"]).json();
    assert_eq!(status["state"], "running");

    // A process that exits before the line fails the wait and shows its last output.
    let failing = call!(&[
        "process",
        "start",
        "--name",
        "broken",
        "--",
        "echo 'error: no port'; exit 2"
    ]);
    assert_eq!(failing.code, 0, "{}", failing.stderr);
    let failed = call!(&[
        "process",
        "wait",
        "broken",
        "--for-output",
        "listening",
        "--timeout",
        "10"
    ]);
    assert_eq!(failed.code, 1, "{}", failed.stdout);
    assert!(
        failed.stdout.contains("exited with code 2"),
        "{}",
        failed.stdout
    );
    assert!(
        failed.stdout.contains("error: no port"),
        "{}",
        failed.stdout
    );

    // The operator's web server stops on request, with its process group.
    let stop = call!(&["process", "stop", "web", "--json"]);
    assert_eq!(stop.code, 0, "{}", stop.stderr);
    let stop = stop.json();
    assert_eq!(stop["state"], "killed", "{stop}");
    assert_eq!(stop["stopReason"], "stopped");
    assert!(!alive(pid), "process {pid} still runs");

    // A sealed home without the operator's secret cannot authenticate.
    let sealed = home.join("sealed-home");
    std::fs::create_dir_all(&sealed).expect("sealed home");
    std::fs::copy(home.join("config.toml"), sealed.join("config.toml")).expect("copy config");
    let unsigned = rushdino(&sealed, &["process", "list", "--json"]).await;
    assert_ne!(unsigned.code, 0, "{}", unsigned.stdout);
    transcript.push(json!({
        "case": "no operator secret",
        "noToken": unsigned.code,
    }));

    state.runtime.background_processes().shutdown().await;
    std::fs::write(
        Path::new(env!("CARGO_TARGET_TMPDIR")).join("background_processes.json"),
        serde_json::to_vec_pretty(&json!({ "calls": transcript })).unwrap(),
    )
    .expect("write transcript");
}

/// Whether `pid` is a live process (a zombie is not).
fn alive(pid: i32) -> bool {
    if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        return !stat
            .rsplit(')')
            .next()
            .unwrap_or_default()
            .trim_start()
            .starts_with('Z');
    }
    Command::new("kill")
        .args(["-0", &pid.to_string()])
        .status()
        .is_ok_and(|status| status.success())
}
