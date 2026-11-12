//! H09: interactive process sessions and one stop path for every owned
//! descendant (A07, A08, A10). Production `build_app_with_state`, real
//! migrations and listeners, the real `rushdino` and `rushdino-supervisor`
//! binaries, actual Seatbelt domains, HMAC and task credentials, and residue
//! planted only while the server is stopped. Evidence goes to
//! `$CARGO_TARGET_TMPDIR/process_sessions/`.
//!
//! Failure modes this guards:
//! - a session loses its handle between input and waits, a wait timeout or
//!   a dropped waiter stops it, or output cursors go backwards;
//! - a retried input request writes its bytes twice, a changed payload under
//!   a used request ID is accepted, or input reaches a closed, expired,
//!   stopped, oneshot or another task's execution;
//! - cancel returns `cancelled` while members may still act, cancel is
//!   refused because the task spent its admissions or the kill switch is
//!   engaged, or a second cancel starts a second stop;
//! - a setsid, double-forked, TERM-ignoring or fork-looping member outlives
//!   the stop; a cooperative member is killed without SIGTERM first;
//! - stopping one domain touches another domain or an unrelated process;
//! - expiry, parent abort, grant revocation and the kill switch take a
//!   different path or leave members running, or a launch racing the kill
//!   switch escapes it;
//! - a process slot is released before termination is confirmed, or a task
//!   with unconfirmed cleanup keeps launching;
//! - a saturated input queue, a hung or malformed control connection or an
//!   output flood delays a stop, or input limits are not enforced;
//! - PTY mode is accepted;
//! - a restarted server revives a stop that was already requested, keeps a
//!   pre-restart task credential working, or a process outlives its
//!   wall-clock deadline while no server runs;
//! - credentials appear in evidence.
use crate::support;

use std::{
    io::Write,
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use rushdino_common::AppConfig;
use serde_json::{Value, json};
use sqlx::SqlitePool;
use support::{
    Evidence, Http, PROVIDER_KEY, assert_error, cli_env, free_port, head_commit,
    process::{
        OUTPUT_MAX, Task, admit, admit_with, call, configure, create_project, developer_dir,
        get_exec, launch, lines, rid, scrub, sdk_path, settle, sh, sha, supervisor_binary,
        supervisor_pids, tool, wait_exec, wait_run,
    },
    start_isolated_server,
};

const SECRET: &str = "h09-operator-secret-5c1d";
const STOP_BOUND: Duration = Duration::from_secs(6);
const INPUT_CHUNK_MAX: usize = 32 * 1024;
const SESSION_INPUT_MAX: usize = 256 * 1024;
const ACTIVE_MAX: u64 = 2;

/// `hold tree DIR TAG`: a root, a child, a setsid double-forked orphan, a
/// child in its own process group and a `posix_spawn`ed copy in a new
/// session, all ignoring SIGTERM and SIGHUP, each appending to
/// `DIR/TAG-ROLE.txt`. `hold forks DIR TAG`: forks a short-lived appender
/// every 5 ms. `hold tick DIR TAG ROLE`: one appender.
const HOLD_C: &str = r#"
#include <fcntl.h>
#include <signal.h>
#include <spawn.h>
#include <stdio.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>

static void append(const char *dir, const char *tag, const char *role, long n) {
  char path[1024], line[64];
  snprintf(path, sizeof path, "%s/%s-%s.txt", dir, tag, role);
  int fd = open(path, O_WRONLY | O_CREAT | O_APPEND, 0600);
  if (fd < 0) return;
  int len = snprintf(line, sizeof line, "%ld\n", n);
  write(fd, line, len);
  close(fd);
}

static void tick(const char *dir, const char *tag, const char *role) {
  for (long n = 0;; n++) {
    append(dir, tag, role, n);
    usleep(50000);
  }
}

int main(int argc, char **argv) {
  if (argc < 4) return 2;
  const char *mode = argv[1], *dir = argv[2], *tag = argv[3];
  signal(SIGTERM, SIG_IGN);
  signal(SIGHUP, SIG_IGN);
  if (!strcmp(mode, "tick") && argc > 4) tick(dir, tag, argv[4]);
  if (!strcmp(mode, "tree")) {
    posix_spawnattr_t attr;
    posix_spawnattr_init(&attr);
    posix_spawnattr_setflags(&attr, POSIX_SPAWN_SETSID);
    char *spawned[] = {argv[0], "tick", (char *)dir, (char *)tag, "spawned", NULL};
    pid_t ignored;
    posix_spawn(&ignored, argv[0], NULL, &attr, spawned, NULL);
    if (fork() == 0) {
      setpgid(0, 0);
      tick(dir, tag, "pgroup");
    }
    if (fork() == 0) {
      if (fork() == 0) {
        setsid();
        if (fork() == 0) tick(dir, tag, "orphan");
        _exit(0);
      }
      tick(dir, tag, "child");
    }
    tick(dir, tag, "root");
  }
  if (!strcmp(mode, "forks")) {
    for (long n = 0;; n++) {
      pid_t pid = fork();
      if (pid == 0) {
        append(dir, tag, "forks", n);
        usleep(20000);
        _exit(0);
      }
      while (waitpid(-1, NULL, WNOHANG) > 0) {
      }
      usleep(5000);
    }
  }
  return 2;
}
"#;

const TREE_ROLES: [&str; 5] = ["root", "child", "orphan", "pgroup", "spawned"];

fn tick_file(project: &Path, tag: &str, role: &str) -> PathBuf {
    project.join("out").join(format!("{tag}-{role}.txt"))
}

// Polling controls detection latency; deadlines remain failure bounds.
const FILE_POLL: Duration = Duration::from_millis(10);
// Writers tick every 50 ms. After confirmed stop, check three tick periods
// for independently observable effects as well as the stop receipt.
const STABILITY_WINDOW: Duration = Duration::from_millis(150);

/// Waits for a file gate written when the child is ready for the next action.
async fn file_ready(file: &Path) {
    tokio::time::timeout(Duration::from_secs(20), async {
        while lines(file) == 0 {
            tokio::time::sleep(FILE_POLL).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("child never reached gate: {file:?}"));
}

/// Waits until every file gains lines, proving each writer runs.
async fn until_growing(files: &[PathBuf]) {
    let before: Vec<usize> = files.iter().map(|f| lines(f)).collect();
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let after: Vec<usize> = files.iter().map(|f| lines(f)).collect();
            // A new file must contain two writes; an existing file must grow.
            if before.iter().zip(&after).all(|(b, a)| *a > (*b).max(1)) {
                return;
            }
            tokio::time::sleep(FILE_POLL).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("writers never all ran: {files:?}"));
}

/// Called only after confirmed-stop evidence. Checks digests throughout
/// three writer ticks and records the before/after snapshots.
async fn quiet(cessation: &mut Vec<Value>, case: &str, files: &[PathBuf]) -> Vec<usize> {
    let snapshot = || {
        files
            .iter()
            .map(|f| {
                let bytes = std::fs::read(f).unwrap_or_default();
                json!({"file": f.file_name().unwrap().to_str(), "lines": lines(f), "sha256": sha(&bytes)})
            })
            .collect::<Vec<_>>()
    };
    let before = snapshot();
    let started = Instant::now();
    let after = loop {
        tokio::time::sleep(FILE_POLL).await;
        let after = snapshot();
        assert_eq!(before, after, "effects continued after stop: {files:?}");
        if started.elapsed() >= STABILITY_WINDOW {
            break after;
        }
    };
    cessation.push(json!({"case": case, "windowMs": started.elapsed().as_millis(), "before": before, "after": after}));
    files.iter().map(|f| lines(f)).collect()
}

fn tree_files(project: &Path, tag: &str) -> Vec<PathBuf> {
    TREE_ROLES
        .iter()
        .map(|role| tick_file(project, tag, role))
        .collect()
}

fn tree(hold: &Path, project: &Path, tag: &str) -> Value {
    json!([
        hold.to_str().unwrap(),
        "tree",
        project.join("out").to_str().unwrap(),
        tag
    ])
}

async fn input(http: &Http, request_id: &str, arguments: Value) -> (u16, Value) {
    call(http, "execution.input", request_id, arguments).await
}

async fn cancel(http: &Http, id: &str) -> (u16, Value) {
    call(http, "execution.cancel", &rid(), json!({"executionId": id})).await
}

fn launched(status: u16, body: &Value) -> (String, Value) {
    assert_eq!(status, 202, "{body}");
    assert_eq!(body["status"], "accepted", "{body}");
    (
        body["executionId"].as_str().unwrap().to_owned(),
        body["data"].clone(),
    )
}

/// Checks a stop that settled after SIGTERM grace and a forced stop.
fn assert_stopped(done: &Value, state: &str, reason: &str) {
    let data = &done["data"];
    assert_eq!(data["state"], state, "{done}");
    assert_eq!(data["stopReason"], reason, "{done}");
    assert_eq!(data["cleanup"], "confirmed_stopped", "{done}");
    assert_eq!(data["stop"]["reason"], reason, "{done}");
    let evidence = &data["stop"]["evidence"];
    assert_eq!(evidence["stop"], "confirmed_stopped", "{done}");
    assert_eq!(evidence["membersLeft"], 0, "{done}");
    assert_eq!(evidence["seenAlive"], 0, "{done}");
    assert!(
        evidence["graceful"]["termSignals"].as_u64().unwrap_or(0) > 0,
        "SIGTERM precedes the forced stop: {done}"
    );
}

async fn task_state(db: &SqlitePool, task: &str) -> String {
    sqlx::query_scalar("SELECT state FROM command_tasks WHERE id = ?")
        .bind(task)
        .fetch_one(db)
        .await
        .unwrap()
}

/// Every admitted run only answers; the scenario drives commands directly.
async fn idle_llm() -> String {
    let chunk = json!({"choices": [{"index": 0, "delta": {"content": "done"}, "finish_reason": "stop"}],
        "usage": {"prompt_tokens": 10, "completion_tokens": 1, "total_tokens": 11}});
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

/// The settled row of an execution whose task can no longer call.
async fn settled_row(db: &SqlitePool, id: &str) -> Value {
    let started = Instant::now();
    loop {
        let row: Option<String> = sqlx::query_scalar(
            "SELECT json_object('state', state, 'stopReason', stop_reason, 'cleanup', cleanup, \
             'stopEvidence', json(stop_evidence)) FROM command_executions \
             WHERE id = ? AND state IN ('succeeded', 'failed', 'expired', 'cancelled', 'unknown')",
        )
        .bind(id)
        .fetch_optional(db)
        .await
        .unwrap();
        if let Some(row) = row {
            return serde_json::from_str(&row).unwrap();
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "{id} never settled"
        );
        tokio::time::sleep(FILE_POLL).await;
    }
}

fn assert_row_stopped(row: &Value, state: &str, reason: &str) {
    assert_eq!(row["state"], state, "{row}");
    assert_eq!(row["stopReason"], reason, "{row}");
    assert_eq!(row["cleanup"], "confirmed_stopped", "{row}");
    assert_eq!(row["stopEvidence"]["stop"], "confirmed_stopped", "{row}");
}

/// The Supervisor home serving `task`.
fn supervisor_home(home: &Path, task: &str) -> PathBuf {
    home.join("sv").join(&sha(task.as_bytes())[..16])
}

/// Journal records of `kind` for `execution`.
fn journal(home: &Path, task: &str, kind: &str, execution: &str) -> Vec<Value> {
    std::fs::read_to_string(supervisor_home(home, task).join("journal.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .map(|entry| entry["r"].clone())
        .filter(|r| r["kind"] == kind && r["execution"] == execution)
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sessions_take_input_and_every_trigger_stops_all_descendants() {
    let mut ev = Evidence::default();
    let llm_base = support::serve(axum::Router::new().merge(
        crate::support::responses_mock::routes(axum::routing::post(idle_llm)),
    ))
    .await;
    let root_dir = tempfile::tempdir().expect("root");
    let root = root_dir.path().canonicalize().unwrap();
    let home = root.join(".rushdino");
    let project = root.join("project");
    std::fs::create_dir_all(project.join("out")).unwrap();
    std::fs::create_dir_all(project.join("bin")).unwrap();
    let project = project.canonicalize().unwrap();
    let helper = supervisor_binary();
    let helper_sha = sha(&std::fs::read(&helper).unwrap());
    let macos = cfg!(all(target_os = "macos", target_arch = "aarch64"));
    let port = free_port();
    let read_roots = if macos { vec![developer_dir()] } else { vec![] };
    let config = configure(
        &home,
        port,
        &llm_base,
        SECRET,
        true,
        &helper,
        read_roots.clone(),
    );
    let server = start_isolated_server(&home, config).await;
    let http = Http::new(port, Some(SECRET));
    let db = SqlitePool::connect(&format!("sqlite://{}", home.join("data.db").display()))
        .await
        .expect("observe db");
    let (alpha, ws) = create_project(&http, "alpha", &project).await;
    let beta_dir = root.join("beta");
    std::fs::create_dir_all(&beta_dir).unwrap();
    let (beta, _) = create_project(&http, "beta", &beta_dir).await;
    let mut tokens: Vec<String> = Vec::new();
    let mut cessation: Vec<Value> = Vec::new();
    let fresh = |_title: &'static str, limits: Option<Value>| {
        let http = &http;
        let alpha = alpha.clone();
        async move {
            let task = admit_with(http, &alpha, "idle", limits).await;
            assert_eq!(wait_run(http, &task.run).await["state"], "completed");
            task
        }
    };
    let other = admit(&http, &beta, "idle").await;
    wait_run(&http, &other.run).await;
    let oh = other.http(port);
    tokens.push(other.token.clone());

    if !macos {
        let t = fresh("unsupported", None).await;
        let (status, refused) = launch(
            &t.http(port),
            &rid(),
            json!({"workspaceId": ws, "argv": ["/bin/cat"], "mode": "session"}),
        )
        .await;
        assert_eq!(status, 503, "{refused}");
        assert_error(&refused, "sandbox_unavailable");
        server.stop().await;
        support::write_evidence(
            "process_sessions",
            &json!({
                "scenario": "H09 process sessions and stop propagation (A07, A08, A10)",
                "commit": head_commit(),
                "os": std::env::consts::OS,
                "result": "sandbox_unavailable on an unsupported host",
            }),
            &ev.events,
            "cargo test -p rushdino-cli --test it process_sessions::\n",
            &[],
        );
        return;
    }
    let clang = tool("clang").expect("clang");
    let sdk = sdk_path();
    let hold = project.join("bin/hold");
    let hold_src = root.join("hold.c");
    std::fs::write(&hold_src, HOLD_C).unwrap();
    let built = std::process::Command::new(&clang)
        .args(["-isysroot", &sdk, "-O1", "-o"])
        .arg(&hold)
        .arg(&hold_src)
        .output()
        .expect("build hold");
    assert!(built.status.success(), "{built:?}");
    let hold_sha = sha(&std::fs::read(&hold).unwrap());

    // --- A07: one owned session across input and repeated bounded waits.
    let s = fresh("sessions", None).await;
    let shh = s.http(port);
    tokens.push(s.token.clone());
    let echo = "while IFS= read -r line; do printf 'got:%s\\n' \"$line\"; done; echo eof";
    let (status, body) = launch(
        &shh,
        &rid(),
        json!({"workspaceId": ws, "argv": sh(echo), "mode": "session", "timeoutMs": 120_000}),
    )
    .await;
    let (echo_id, data) = launched(status, &body);
    ev.record("A07.launch", "http", body.clone());
    let session = data["sessionId"].as_str().expect("session id").to_owned();
    assert!(session.starts_with("ses_"), "{data}");
    assert_eq!(data["mode"], "session", "{data}");
    let deadline = data["limits"]["deadlineAt"].clone();
    let first_rid = rid();
    let hello = json!({"executionId": echo_id, "sessionId": session, "data": "hello\n"});
    let (status, sent) = input(&shh, &first_rid, hello.clone()).await;
    ev.record(
        "A07.input.1",
        "http",
        json!({"status": status, "body": sent}),
    );
    assert_eq!(status, 200, "{sent}");
    assert_eq!(sent["data"]["sequence"], 1, "{sent}");
    assert_eq!(sent["data"]["bytes"], 6);
    assert_eq!(sent["data"]["sessionId"], session);
    assert_eq!(sent["data"]["sha256"], sha(b"hello\n"));
    let (_, snap) = get_exec(&shh, &echo_id, json!({})).await;
    let version = snap["data"]["version"].as_i64().unwrap();
    let (status, first) = wait_exec(
        &shh,
        &echo_id,
        json!({"cursor": version, "timeoutMs": 10_000}),
    )
    .await;
    ev.record("A07.wait.1", "http", first.clone());
    assert_eq!(status, 200, "{first}");
    assert_eq!(first["data"]["timedOut"], false, "output ends the wait");
    assert_eq!(first["data"]["sessionId"], session);
    assert_eq!(first["data"]["state"], "running");
    assert_eq!(first["data"]["output"]["stdout"]["content"], "got:hello\n");
    let next = first["data"]["output"]["stdout"]["nextOffset"]
        .as_u64()
        .unwrap();
    let started = Instant::now();
    let (_, second) = wait_exec(
        &shh,
        &echo_id,
        json!({"cursor": version, "stdoutOffset": next, "timeoutMs": 700}),
    )
    .await;
    ev.record("A07.wait.2", "http", second.clone());
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(second["data"]["timedOut"], true, "{second}");
    assert_eq!(
        second["data"]["state"], "running",
        "a wait timeout is not a stop"
    );
    assert_eq!(second["data"]["sessionId"], session);
    assert_eq!(second["data"]["output"]["stdout"]["offset"], next);
    assert_eq!(second["data"]["limits"]["deadlineAt"], deadline);
    let (status, replay) = input(&shh, &first_rid, hello.clone()).await;
    ev.record(
        "A07.input.retry",
        "http",
        json!({"status": status, "body": replay}),
    );
    assert_eq!(status, 200, "{replay}");
    assert_eq!(replay["replayed"], true);
    assert_eq!(replay["data"]["sequence"], 1);
    let (status, changed) = input(
        &shh,
        &first_rid,
        json!({"executionId": echo_id, "sessionId": session, "data": "other\n"}),
    )
    .await;
    assert_eq!(status, 409, "{changed}");
    assert_error(&changed, "request_conflict");
    let (status, binary) = input(
        &shh,
        &rid(),
        json!({"executionId": echo_id, "sessionId": session, "data": STANDARD.encode("b64 line\n"), "encoding": "base64"}),
    )
    .await;
    assert_eq!(status, 200, "{binary}");
    assert_eq!(binary["data"]["sequence"], 2);
    let cli_args = [
        "execution",
        "input",
        "--task-id",
        s.id.as_str(),
        "--execution-id",
        echo_id.as_str(),
        "--session-id",
        session.as_str(),
        "--data",
        "from cli\n",
    ];
    let via_cli = cli_env(&home, &[], &cli_args).await;
    ev.cli("A07.input.cli", &cli_args, &via_cli);
    assert_eq!(via_cli.code, 0, "{}", via_cli.stderr);
    assert_eq!(via_cli.envelope()["data"]["sequence"], 3);
    let absent = json!({"executionId": "exe_00000000000000000000000000000000", "sessionId": session, "data": "x\n"});
    let (_, absent_body) = input(&oh, &rid(), absent).await;
    for (who, caller, arguments) in [
        (
            "cross-task",
            &oh,
            json!({"executionId": echo_id, "sessionId": session, "data": "x\n"}),
        ),
        (
            "wrong-session",
            &shh,
            json!({"executionId": echo_id, "sessionId": "ses_00000000000000000000000000000000", "data": "x\n"}),
        ),
    ] {
        let (status, hidden) = input(caller, &rid(), arguments).await;
        ev.record(
            &format!("A07.input.{who}"),
            "http",
            json!({"status": status, "body": hidden}),
        );
        assert_eq!(status, 404, "{who}: {hidden}");
        assert_error(&hidden, "not_found");
        if who == "cross-task" {
            assert_eq!(hidden["error"]["message"], absent_body["error"]["message"]);
        }
    }
    let (status, closing) = input(
        &shh,
        &rid(),
        json!({"executionId": echo_id, "sessionId": session, "closeInput": true}),
    )
    .await;
    assert_eq!(status, 200, "{closing}");
    assert_eq!(closing["data"]["sequence"], 4);
    assert_eq!(closing["data"]["closed"], true);
    let done = settle(&shh, &echo_id).await;
    ev.record("A07.settled", "http", done.clone());
    assert_eq!(done["data"]["state"], "succeeded", "{done}");
    assert_eq!(done["data"]["sessionId"], session);
    assert_eq!(done["data"]["session"]["inputSequence"], 4);
    assert_eq!(done["data"]["session"]["inputClosed"], true);
    assert_eq!(
        done["data"]["output"]["stdout"]["content"], "got:hello\ngot:b64 line\ngot:from cli\neof\n",
        "each input reached the program once, in order"
    );
    let delivered = journal(&home, &s.id, "input", &echo_id);
    assert_eq!(
        delivered
            .iter()
            .map(|r| r["inputSeq"].clone())
            .collect::<Vec<_>>(),
        vec![json!(1), json!(2), json!(3), json!(4)],
        "the Supervisor applied each sequence once"
    );
    let (status, closed) = input(
        &shh,
        &rid(),
        json!({"executionId": echo_id, "sessionId": session, "data": "late\n"}),
    )
    .await;
    ev.record(
        "A07.input.closed",
        "http",
        json!({"status": status, "body": closed}),
    );
    assert_error(&closed, "session_closed");
    let (status, oneshot) = launch(
        &shh,
        &rid(),
        json!({"workspaceId": ws, "argv": sh("echo ready > out/oneshot-ready; while [ ! -f out/oneshot-release ]; do sleep 0.01; done"), "mode": "oneshot"}),
    )
    .await;
    let (oneshot_id, oneshot_data) = launched(status, &oneshot);
    assert_eq!(oneshot_data["sessionId"], Value::Null);
    file_ready(&project.join("out/oneshot-ready")).await;
    let (status, no_session) = input(
        &shh,
        &rid(),
        json!({"executionId": oneshot_id, "sessionId": session, "data": "x\n"}),
    )
    .await;
    assert_eq!(status, 404, "{no_session}");
    assert_error(&no_session, "not_found");
    std::fs::write(project.join("out/oneshot-release"), b"release\n").unwrap();
    settle(&shh, &oneshot_id).await;

    // PTY-only programs get the documented unsupported mode.
    let (status, pty) = launch(
        &shh,
        &rid(),
        json!({"workspaceId": ws, "argv": ["/usr/bin/tty"], "mode": "pty"}),
    )
    .await;
    ev.record(
        "A07.pty-mode",
        "http",
        json!({"status": status, "body": pty}),
    );
    assert_eq!(status, 404, "{pty}");
    assert_error(&pty, "command_unavailable");
    assert_eq!(pty["error"]["details"]["mode"], "pty");
    let (status, body) = launch(
        &shh,
        &rid(),
        json!({"workspaceId": ws, "argv": ["/usr/bin/tty"], "mode": "session"}),
    )
    .await;
    let (tty_id, _) = launched(status, &body);
    let tty = settle(&shh, &tty_id).await;
    ev.record("A07.tty-in-session", "http", tty.clone());
    assert_eq!(tty["data"]["state"], "failed", "{tty}");
    assert_eq!(tty["data"]["output"]["stdout"]["content"], "not a tty\n");

    // --- A10: input, queue, output and process-count limits.
    let l = fresh("limits", None).await;
    let lh = l.http(port);
    tokens.push(l.token.clone());
    let (status, body) = launch(
        &lh,
        &rid(),
        json!({"workspaceId": ws, "argv": ["/bin/cat"], "mode": "session"}),
    )
    .await;
    let (cat_id, cat) = launched(status, &body);
    let cat_session = cat["sessionId"].as_str().unwrap().to_owned();
    let chunk = "a".repeat(INPUT_CHUNK_MAX);
    let (status, oversized) = input(
        &lh,
        &rid(),
        json!({"executionId": cat_id, "sessionId": cat_session, "data": format!("{chunk}b")}),
    )
    .await;
    ev.record(
        "A10.input-chunk",
        "http",
        json!({"status": status, "code": oversized["error"]["code"]}),
    );
    assert_eq!(status, 413, "{oversized}");
    assert_error(&oversized, "payload_too_large");
    for n in 0..SESSION_INPUT_MAX / INPUT_CHUNK_MAX {
        let (status, fed) = input(
            &lh,
            &rid(),
            json!({"executionId": cat_id, "sessionId": cat_session, "data": chunk}),
        )
        .await;
        assert_eq!(status, 200, "chunk {n}: {fed}");
    }
    let (status, over) = input(
        &lh,
        &rid(),
        json!({"executionId": cat_id, "sessionId": cat_session, "data": "z"}),
    )
    .await;
    ev.record(
        "A10.session-input-total",
        "http",
        json!({"status": status, "body": over}),
    );
    assert_eq!(status, 409, "{over}");
    assert_error(&over, "limit_exceeded");
    assert_eq!(over["error"]["details"]["limit"], "session_input_bytes");
    let (status, stopping) = cancel(&lh, &cat_id).await;
    assert_eq!(status, 202, "{stopping}");
    let cat_done = settle(&lh, &cat_id).await;
    ev.record("A10.stop-closes-stdin-first", "http", cat_done.clone());
    assert_eq!(cat_done["data"]["state"], "cancelled", "{cat_done}");
    assert_eq!(
        cat_done["data"]["exit"],
        json!({"code": 0, "signal": null}),
        "the stop closed stdin first and cat ended on EOF: {cat_done}"
    );
    assert_eq!(cat_done["data"]["output"]["truncated"], false);
    assert_eq!(cat_done["data"]["cleanup"], "confirmed_stopped");

    // A program that never reads: the queue saturates, calls stay fast and
    // the stop is not delayed.
    let (status, body) = launch(
        &lh,
        &rid(),
        json!({"workspaceId": ws, "argv": ["/bin/sleep", "60"], "mode": "session"}),
    )
    .await;
    let (stall_id, stall) = launched(status, &body);
    let stall_session = stall["sessionId"].as_str().unwrap().to_owned();
    let mut saturated = None;
    for n in 0..SESSION_INPUT_MAX / INPUT_CHUNK_MAX {
        let started = Instant::now();
        let (status, fed) = input(
            &lh,
            &rid(),
            json!({"executionId": stall_id, "sessionId": stall_session, "data": chunk}),
        )
        .await;
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "input {n} blocked on a full pipe"
        );
        if status != 200 {
            saturated = Some(fed);
            break;
        }
    }
    let saturated = saturated.expect("the input queue saturated");
    ev.record("A10.input-queue", "http", saturated.clone());
    assert_error(&saturated, "limit_exceeded");
    assert_eq!(saturated["error"]["details"]["limit"], "input_queue");
    let started = Instant::now();
    let (status, _) = cancel(&lh, &stall_id).await;
    assert_eq!(status, 202);
    let stalled = settle(&lh, &stall_id).await;
    ev.record(
        "A10.saturated-stop",
        "http",
        json!({"elapsedMs": started.elapsed().as_millis() as u64, "done": stalled}),
    );
    assert!(
        started.elapsed() < STOP_BOUND,
        "saturation delayed the stop"
    );
    assert_eq!(stalled["data"]["state"], "cancelled", "{stalled}");

    // An output flood inside a session stops the domain and closes input.
    let (status, body) = launch(
        &lh,
        &rid(),
        json!({"workspaceId": ws, "argv": ["/usr/bin/yes", "flood"], "mode": "session"}),
    )
    .await;
    let (flood_id, flood) = launched(status, &body);
    let flooded = settle(&lh, &flood_id).await;
    ev.record("A10.session-flood", "http", flooded.clone());
    assert_eq!(flooded["data"]["state"], "failed", "{flooded}");
    assert_eq!(flooded["data"]["stopReason"], "output_limit");
    assert_eq!(flooded["data"]["cleanup"], "confirmed_stopped");
    assert_eq!(flooded["data"]["output"]["truncated"], true);
    assert!(
        flooded["data"]["output"]["stdout"]["sizeBytes"]
            .as_u64()
            .unwrap()
            <= OUTPUT_MAX
    );
    let (_, after_flood) = input(
        &lh,
        &rid(),
        json!({"executionId": flood_id, "sessionId": flood["sessionId"], "data": "x\n"}),
    )
    .await;
    assert_error(&after_flood, "session_closed");

    // Process slots: two per task, held until termination is confirmed.
    let q = fresh("slots", None).await;
    let qh = q.http(port);
    tokens.push(q.token.clone());
    let (status, body) = launch(
        &qh,
        &rid(),
        json!({"workspaceId": ws, "argv": ["/bin/sleep", "30"], "mode": "oneshot"}),
    )
    .await;
    let (sleeper, _) = launched(status, &body);
    let (status, body) = launch(
        &qh,
        &rid(),
        json!({"workspaceId": ws, "argv": tree(&hold, &project, "slot"), "mode": "oneshot"}),
    )
    .await;
    let (slot_tree, _) = launched(status, &body);
    until_growing(&tree_files(&project, "slot")).await;
    let third = json!({"workspaceId": ws, "argv": ["/usr/bin/true"], "mode": "oneshot"});
    let (status, full) = launch(&qh, &rid(), third.clone()).await;
    ev.record(
        "A10.process-slots",
        "http",
        json!({"status": status, "body": full}),
    );
    assert_eq!(status, 409, "{full}");
    assert_error(&full, "limit_exceeded");
    assert_eq!(full["error"]["details"]["limit"], "active_processes");
    assert_eq!(full["error"]["details"]["max"], ACTIVE_MAX);
    let (status, requested) = cancel(&qh, &slot_tree).await;
    ev.record(
        "A08.cancel-receipt",
        "http",
        json!({"status": status, "body": requested}),
    );
    assert_eq!(status, 202, "{requested}");
    assert_eq!(requested["data"]["state"], "cancel_requested");
    assert_eq!(requested["data"]["cleanup"], "stopping");
    let (status, held) = launch(&qh, &rid(), third.clone()).await;
    ev.record(
        "A10.slot-held-while-stopping",
        "http",
        json!({"status": status, "body": held}),
    );
    assert_eq!(status, 409, "the stopping domain keeps its slot: {held}");
    assert_eq!(held["error"]["details"]["limit"], "active_processes");
    let slot_done = settle(&qh, &slot_tree).await;
    assert_stopped(&slot_done, "cancelled", "cancel");
    assert_eq!(slot_done["data"]["stop"]["evidence"]["forced"], true);
    let (status, freed) = launch(&qh, &rid(), third.clone()).await;
    assert_eq!(status, 202, "confirmed termination frees the slot: {freed}");
    let (status, _) = cancel(&qh, &sleeper).await;
    assert_eq!(status, 202);
    settle(&qh, &sleeper).await;

    // Cancel needs no admission: a task that spent its budget still stops.
    let b = fresh("budget", Some(json!({"maxAdmissions": 2}))).await;
    let bh = b.http(port);
    tokens.push(b.token.clone());
    let (status, body) = launch(
        &bh,
        &rid(),
        json!({"workspaceId": ws, "argv": ["/bin/sleep", "30"], "mode": "oneshot"}),
    )
    .await;
    let (budget_sleeper, _) = launched(status, &body);
    let (status, _) = launch(&bh, &rid(), third.clone()).await;
    assert_eq!(status, 202);
    let (status, spent) = launch(&bh, &rid(), third.clone()).await;
    assert_eq!(status, 409, "{spent}");
    let (status, stopped) = cancel(&bh, &budget_sleeper).await;
    ev.record(
        "A08.cancel-without-budget",
        "http",
        json!({"status": status, "body": stopped}),
    );
    assert_eq!(status, 202, "{stopped}");
    assert_eq!(
        settle(&bh, &budget_sleeper).await["data"]["state"],
        "cancelled"
    );
    let used: i64 = sqlx::query_scalar("SELECT admissions_used FROM command_tasks WHERE id = ?")
        .bind(&b.id)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(used, 2, "cancel took no admission");

    // --- A08: cancel stops a detached, TERM-ignoring tree while another
    // domain and an unrelated sentinel keep running.
    let c = fresh("cancel", None).await;
    let ch = c.http(port);
    tokens.push(c.token.clone());
    let n = fresh("neighbour", None).await;
    let nh = n.http(port);
    tokens.push(n.token.clone());
    let mut sentinel = std::process::Command::new("/bin/sleep")
        .arg("300")
        .spawn()
        .expect("sentinel");
    let (status, body) = launch(
        &nh,
        &rid(),
        json!({"workspaceId": ws, "argv": tree(&hold, &project, "neighbour"), "mode": "oneshot"}),
    )
    .await;
    let (neighbour, _) = launched(status, &body);
    let (status, body) = launch(
        &ch,
        &rid(),
        json!({"workspaceId": ws, "argv": tree(&hold, &project, "victim"), "mode": "session"}),
    )
    .await;
    let (victim, victim_data) = launched(status, &body);
    let victim_files = tree_files(&project, "victim");
    let neighbour_files = tree_files(&project, "neighbour");
    until_growing(&victim_files).await;
    until_growing(&neighbour_files).await;
    // A hung connection, an oversized frame and a forged frame on the
    // control socket must not delay the stop.
    let socket = supervisor_home(&home, &c.id).join("c");
    let mut hung = UnixStream::connect(&socket).expect("hang a connection");
    hung.write_all(&[0, 0]).unwrap();
    let mut huge = UnixStream::connect(&socket).expect("oversized frame");
    huge.write_all(&u32::MAX.to_be_bytes()).unwrap();
    let mut forged = UnixStream::connect(&socket).expect("forged frame");
    let frame = json!({"b": json!({"type": "stop", "task": c.id, "execution": neighbour, "server_gen": i64::MAX}).to_string(), "mac": "00"}).to_string();
    forged
        .write_all(&(frame.len() as u32).to_be_bytes())
        .unwrap();
    forged.write_all(frame.as_bytes()).unwrap();
    let cancel_args = [
        "execution",
        "cancel",
        "--task-id",
        c.id.as_str(),
        "--execution-id",
        victim.as_str(),
        "--reason",
        "operator stop",
    ];
    let started = Instant::now();
    let via_cli = cli_env(&home, &[], &cancel_args).await;
    ev.cli("A08.cancel.cli", &cancel_args, &via_cli);
    assert_eq!(via_cli.code, 6, "stop pending: {}", via_cli.stderr);
    let receipt = via_cli.envelope();
    assert_eq!(receipt["status"], "accepted");
    assert_eq!(receipt["data"]["state"], "cancel_requested");
    let (_, during) = get_exec(&ch, &victim, json!({})).await;
    assert_eq!(during["data"]["state"], "cancel_requested", "{during}");
    let (_, fenced) = input(
        &ch,
        &rid(),
        json!({"executionId": victim, "sessionId": victim_data["sessionId"], "data": "x\n"}),
    )
    .await;
    assert_error(&fenced, "session_closed");
    let victim_done = settle(&ch, &victim).await;
    let elapsed = started.elapsed();
    ev.record(
        "A08.cancel.settled",
        "http",
        json!({"elapsedMs": elapsed.as_millis() as u64, "done": victim_done}),
    );
    assert!(elapsed < STOP_BOUND, "stop took {elapsed:?}");
    assert_stopped(&victim_done, "cancelled", "cancel");
    assert_eq!(victim_done["data"]["stop"]["detail"], "operator stop");
    assert_eq!(victim_done["data"]["stop"]["evidence"]["forced"], true);
    assert_eq!(victim_done["data"]["session"]["inputClosed"], true);
    quiet(&mut cessation, "A08.cancel", &victim_files).await;
    until_growing(&neighbour_files).await;
    assert!(
        sentinel.try_wait().unwrap().is_none(),
        "the unrelated sentinel survives"
    );
    drop((hung, huge, forged));
    let (_, again) = cancel(&ch, &victim).await;
    assert_eq!(again["status"], "succeeded", "{again}");
    assert_eq!(again["data"]["state"], "cancelled");
    assert_eq!(again["data"]["alreadyTerminal"], true);
    assert_eq!(
        journal(&home, &c.id, "stopping", &victim).len(),
        1,
        "one stop for repeated cancels"
    );
    let (status, foreign) = cancel(&oh, &neighbour).await;
    assert_eq!(status, 404, "{foreign}");
    assert_error(&foreign, "not_found");

    // Let this independent task's full deadline elapse during the stop cases.
    let x = fresh("expiry", Some(json!({"deadlineMs": 7000}))).await;
    let xh = x.http(port);
    tokens.push(x.token.clone());
    let (status, body) = launch(
        &xh,
        &rid(),
        json!({"workspaceId": ws, "argv": tree(&hold, &project, "expiry"), "mode": "session", "timeoutMs": 600_000}),
    )
    .await;
    let (expiring, expiring_data) = launched(status, &body);
    assert_eq!(
        expiring_data["limits"]["clampedToTask"], true,
        "{expiring_data}"
    );
    until_growing(&tree_files(&project, "expiry")).await;

    // A cooperative program gets SIGTERM and exits inside the grace.
    let graceful = project.join("out/graceful.txt");
    let (status, body) = launch(
        &ch,
        &rid(),
        json!({
            "workspaceId": ws,
            "argv": sh("trap 'echo term > out/graceful.txt; exit 0' TERM; echo ready > out/graceful-ready; while :; do sleep 0.05; done"),
            "mode": "oneshot",
        }),
    )
    .await;
    let (coop, _) = launched(status, &body);
    file_ready(&project.join("out/graceful-ready")).await;
    let (status, _) = cancel(&ch, &coop).await;
    assert_eq!(status, 202);
    let coop_done = settle(&ch, &coop).await;
    ev.record("A08.graceful", "http", coop_done.clone());
    assert_stopped(&coop_done, "cancelled", "cancel");
    assert_eq!(coop_done["data"]["stop"]["evidence"]["forced"], false);
    assert_eq!(std::fs::read_to_string(&graceful).unwrap(), "term\n");

    // Forks racing the stop: nothing escapes, three times over.
    for round in 0..3 {
        let tag = format!("race{round}");
        let (status, body) = launch(
            &ch,
            &rid(),
            json!({"workspaceId": ws, "argv": [hold.to_str().unwrap(), "forks", project.join("out").to_str().unwrap(), tag], "mode": "oneshot"}),
        )
        .await;
        let (racer, _) = launched(status, &body);
        let forks = vec![tick_file(&project, &tag, "forks")];
        until_growing(&forks).await;
        let (status, _) = cancel(&ch, &racer).await;
        assert_eq!(status, 202);
        let raced = settle(&ch, &racer).await;
        ev.record(&format!("A08.fork-race.{round}"), "http", raced.clone());
        assert_stopped(&raced, "cancelled", "cancel");
        quiet(&mut cessation, "A08.fork-race", &forks).await;
    }
    until_growing(&neighbour_files).await;
    let (status, _) = cancel(&nh, &neighbour).await;
    assert_eq!(status, 202);
    assert_stopped(&settle(&nh, &neighbour).await, "cancelled", "cancel");
    quiet(&mut cessation, "A08.neighbour", &neighbour_files).await;
    assert!(sentinel.try_wait().unwrap().is_none());

    // --- A08: expiry, parent abort, revocation and the kill switch share
    // the stop path, each with its own reason.
    let (status, body) = launch(
        &ch,
        &rid(),
        json!({"workspaceId": ws, "argv": tree(&hold, &project, "deadline"), "mode": "session", "timeoutMs": 2000}),
    )
    .await;
    let (short, short_data) = launched(status, &body);
    let short_done = settle(&ch, &short).await;
    ev.record("A08.process-deadline", "http", short_done.clone());
    assert_stopped(&short_done, "expired", "deadline");
    quiet(
        &mut cessation,
        "A08.process-deadline",
        &tree_files(&project, "deadline"),
    )
    .await;
    let (_, late) = input(
        &ch,
        &rid(),
        json!({"executionId": short, "sessionId": short_data["sessionId"], "data": "x\n"}),
    )
    .await;
    ev.record("A08.process-deadline.input", "http", late.clone());
    assert_error(&late, "expired");

    let expiry_done = settled_row(&db, &expiring).await;
    ev.record("A08.task-expiry", "db", expiry_done.clone());
    assert_row_stopped(&expiry_done, "expired", "deadline");
    quiet(
        &mut cessation,
        "A08.task-expiry",
        &tree_files(&project, "expiry"),
    )
    .await;
    let (status, late) = call(&xh, "system.health", &rid(), json!({})).await;
    assert_eq!(status, 409, "{late}");
    assert_error(&late, "task_inactive");

    let p = fresh("abort", None).await;
    let ph = p.http(port);
    tokens.push(p.token.clone());
    let (status, body) = launch(
        &ph,
        &rid(),
        json!({"workspaceId": ws, "argv": tree(&hold, &project, "abort"), "mode": "oneshot"}),
    )
    .await;
    let (aborted, _) = launched(status, &body);
    until_growing(&tree_files(&project, "abort")).await;
    let (status, run) = http
        .post(&format!("/api/runs/{}/abort", p.run), &json!({}))
        .await;
    ev.record(
        "A08.parent-abort",
        "http",
        json!({"status": status, "run": run["state"]}),
    );
    assert_eq!(status, 200, "{run}");
    let abort_done = settled_row(&db, &aborted).await;
    ev.record("A08.parent-abort.settled", "db", abort_done.clone());
    assert_row_stopped(&abort_done, "cancelled", "parent_abort");
    quiet(
        &mut cessation,
        "A08.parent-abort",
        &tree_files(&project, "abort"),
    )
    .await;
    assert_eq!(task_state(&db, &p.id).await, "cancelled");
    let (status, revoked) = call(&ph, "system.health", &rid(), json!({})).await;
    assert!(status == 401 || status == 409, "{revoked}");

    let gamma_dir = root.join("gamma");
    std::fs::create_dir_all(gamma_dir.join("out")).unwrap();
    let gamma_dir = gamma_dir.canonicalize().unwrap();
    let (gamma, gamma_ws) = create_project(&http, "gamma", &gamma_dir).await;
    let g = admit(&http, &gamma, "idle").await;
    wait_run(&http, &g.run).await;
    let gh = g.http(port);
    tokens.push(g.token.clone());
    let (status, body) = launch(
        &gh,
        &rid(),
        json!({"workspaceId": gamma_ws, "argv": [hold.to_str().unwrap(), "tree", gamma_dir.join("out").to_str().unwrap(), "revoked"], "mode": "oneshot"}),
    )
    .await;
    let (revoked_id, _) = launched(status, &body);
    let revoked_files = tree_files(&gamma_dir, "revoked");
    until_growing(&revoked_files).await;
    let (status, deleted) = http
        .send("DELETE", &format!("/api/projects/{gamma}"), None)
        .await;
    assert_eq!(status, 200, "{deleted}");
    let revoked_done = settled_row(&db, &revoked_id).await;
    ev.record("A08.revocation", "db", revoked_done.clone());
    assert_row_stopped(&revoked_done, "cancelled", "grant_revoked");
    quiet(&mut cessation, "A08.revocation", &revoked_files).await;

    // The kill switch stops every task's domains, including launches that
    // race it, and leaves the tasks usable after release.
    let k1 = fresh("kill one", None).await;
    let k2 = fresh("kill two", None).await;
    let (k1h, k2h) = (k1.http(port), k2.http(port));
    tokens.extend([k1.token.clone(), k2.token.clone()]);
    let (status, body) = launch(
        &k1h,
        &rid(),
        json!({"workspaceId": ws, "argv": tree(&hold, &project, "kill1"), "mode": "session"}),
    )
    .await;
    let (kill1, kill1_data) = launched(status, &body);
    let (status, body) = launch(
        &k2h,
        &rid(),
        json!({"workspaceId": ws, "argv": tree(&hold, &project, "kill2"), "mode": "oneshot"}),
    )
    .await;
    let (kill2, _) = launched(status, &body);
    let mut kill_files = tree_files(&project, "kill1");
    kill_files.extend(tree_files(&project, "kill2"));
    until_growing(&kill_files).await;
    let k3 = fresh("kill three", None).await;
    tokens.push(k3.token.clone());
    let racers: Vec<_> = [&k1, &k2, &k3, &k3]
        .into_iter()
        .enumerate()
        .map(|(i, task)| {
            let http = Task::http(task, port);
            let argv = tree(&hold, &project, &format!("killrace{i}"));
            let ws = ws.clone();
            tokio::spawn(async move {
                let (status, body) = launch(
                    &http,
                    &rid(),
                    json!({"workspaceId": ws, "argv": argv, "mode": "oneshot"}),
                )
                .await;
                (http, status, body)
            })
        })
        .collect();
    let (status, engaged) = http
        .post("/api/system/kill-switch", &json!({"engaged": true}))
        .await;
    assert_eq!(status, 200, "{engaged}");
    let mut raced_ids = Vec::new();
    for racer in racers {
        let (http, status, body) = racer.await.unwrap();
        ev.record(
            "A08.kill-switch.race",
            "http",
            json!({"status": status, "result": body["status"], "code": body["error"]["code"]}),
        );
        if status == 202 {
            raced_ids.push((http, body["executionId"].as_str().unwrap().to_owned()));
        } else {
            assert_error(&body, "halted");
        }
    }
    let (_, halted_input) = input(
        &k1h,
        &rid(),
        json!({"executionId": kill1, "sessionId": kill1_data["sessionId"], "data": "x\n"}),
    )
    .await;
    assert!(
        halted_input["error"]["code"] == "halted"
            || halted_input["error"]["code"] == "session_closed",
        "{halted_input}"
    );
    for (h, id) in [(&k1h, &kill1), (&k2h, &kill2)] {
        let done = settle(h, id).await;
        ev.record("A08.kill-switch", "http", done.clone());
        assert_stopped(&done, "cancelled", "kill_switch");
    }
    for (h, id) in &raced_ids {
        let done = settle(h, id).await;
        assert_eq!(
            done["data"]["state"], "cancelled",
            "a racing launch escaped: {done}"
        );
        assert_eq!(done["data"]["stopReason"], "kill_switch");
        assert_eq!(done["data"]["cleanup"], "confirmed_stopped");
    }
    let mut all_kill = kill_files.clone();
    for i in 0..4 {
        all_kill.extend(tree_files(&project, &format!("killrace{i}")));
    }
    quiet(&mut cessation, "A08.kill-switch", &all_kill).await;
    let (status, refused) = launch(&k1h, &rid(), third.clone()).await;
    assert_eq!(status, 409, "{refused}");
    assert_error(&refused, "halted");
    let (status, released) = http
        .post("/api/system/kill-switch", &json!({"engaged": false}))
        .await;
    assert_eq!(status, 200, "{released}");
    assert_eq!(task_state(&db, &k1.id).await, "running");
    let (status, resumed) = launch(&k1h, &rid(), third.clone()).await;
    assert_eq!(status, 202, "the task continues after release: {resumed}");
    settle(&k1h, resumed["executionId"].as_str().unwrap()).await;

    // --- Restart: a requested stop survives the server, a wall-clock
    // deadline holds while no server runs, unconfirmed cleanup blocks.
    let r1 = fresh("restart cancel", None).await;
    let r2 = fresh("restart expiry", Some(json!({"deadlineMs": 9000}))).await;
    let r3 = fresh("restart residue", None).await;
    tokens.extend([r1.token.clone(), r2.token.clone(), r3.token.clone()]);
    let (status, body) = launch(
        &r1.http(port),
        &rid(),
        json!({"workspaceId": ws, "argv": tree(&hold, &project, "restart1"), "mode": "oneshot", "timeoutMs": 120_000}),
    )
    .await;
    let (restart1, _) = launched(status, &body);
    let (status, body) = launch(
        &r2.http(port),
        &rid(),
        json!({"workspaceId": ws, "argv": tree(&hold, &project, "restart2"), "mode": "oneshot", "timeoutMs": 120_000}),
    )
    .await;
    let (restart2, restart2_data) = launched(status, &body);
    assert_eq!(restart2_data["limits"]["clampedToTask"], true);
    let restart2_deadline = chrono::DateTime::parse_from_rfc3339(
        restart2_data["limits"]["deadlineAt"].as_str().unwrap(),
    )
    .unwrap();
    let (r1_files, r2_files) = (
        tree_files(&project, "restart1"),
        tree_files(&project, "restart2"),
    );
    until_growing(&r1_files).await;
    until_growing(&r2_files).await;
    let r1h = r1.http(port);
    let (status, body) = launch(
        &r1h,
        &rid(),
        json!({"workspaceId": ws, "argv": sh(echo), "mode": "session", "timeoutMs": 120_000}),
    )
    .await;
    let (echo2, echo2_data) = launched(status, &body);
    let echo2_session = echo2_data["sessionId"].as_str().unwrap().to_owned();
    for line in ["before\n", "acked\n"] {
        let (status, sent) = input(
            &r1h,
            &rid(),
            json!({"executionId": echo2, "sessionId": echo2_session, "data": line}),
        )
        .await;
        assert_eq!(status, 200, "{sent}");
    }
    let (_, seen) = wait_exec(
        &r1h,
        &echo2,
        json!({"cursor": 1000, "stdoutOffset": 11, "timeoutMs": 10_000}),
    )
    .await;
    assert_eq!(seen["data"]["output"]["stdout"]["sizeBytes"], 21, "{seen}");
    server.stop().await;
    // A lost acknowledgement of an applied input, and an input committed
    // but never sent.
    sqlx::query(
        "UPDATE command_execution_inputs SET state = 'pending', settled_at = NULL \
         WHERE execution_id = ? AND sequence = 2",
    )
    .bind(&echo2)
    .execute(&db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO command_execution_inputs (execution_id, sequence, request_id, state, data, \
         sha256, close_input, created_at) VALUES (?, 3, ?, 'pending', ?, ?, 0, ?)",
    )
    .bind(&echo2)
    .bind(rid())
    .bind(b"planted\n".as_slice())
    .bind(sha(b"planted\n"))
    .bind(chrono::Utc::now().to_rfc3339())
    .execute(&db)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE command_executions SET state = 'cancel_requested', version = version + 1, \
         stop_reason = 'cancel', cleanup = 'stopping', stop_requested_at = ? WHERE id = ?",
    )
    .bind(chrono::Utc::now().to_rfc3339())
    .bind(&restart1)
    .execute(&db)
    .await
    .unwrap();
    let residue = format!("exe_{}", uuid::Uuid::new_v4().simple());
    let now = chrono::Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT INTO command_executions (id, task_id, invocation_id, request_id, kind, state, \
         workspace_id, argv, cwd, env_names, timeout_ms, deadline_at, output_max_bytes, server_boot, \
         domain_id, launch, stop_reason, cleanup, created_at, settled_at, updated_at) \
         VALUES (?, ?, ?, ?, 'process', 'unknown', ?, '[\"/bin/sleep\"]', '', '[]', 1000, ?, ?, \
         'crashed-boot', ?, '{\"outcome\":\"launched\"}', 'cancel', 'unconfirmed', ?, ?, ?)",
    )
    .bind(&residue)
    .bind(&r3.id)
    .bind(uuid::Uuid::new_v4().to_string())
    .bind(rid())
    .bind(&ws)
    .bind(&now)
    .bind(OUTPUT_MAX as i64)
    .bind(uuid::Uuid::new_v4().simple().to_string())
    .bind(&now)
    .bind(&now)
    .bind(&now)
    .execute(&db)
    .await
    .unwrap();
    until_growing(&r1_files).await;
    // The Supervisor must stop the domain without a running server. Keep
    // the original deadline + STOP_BOUND budget, but finish on its receipt.
    let until = restart2_deadline + chrono::Duration::from_std(STOP_BOUND).unwrap();
    let stopped = loop {
        if let Some(stopped) = journal(&home, &r2.id, "stopped", &restart2).pop() {
            break stopped;
        }
        assert!(
            chrono::Utc::now() < until,
            "deadline stop not confirmed: {restart2}"
        );
        tokio::time::sleep(FILE_POLL).await;
    };
    assert_eq!(stopped["reason"], "deadline", "{stopped}");
    assert_eq!(stopped["cleanup"], "confirmed_stopped", "{stopped}");
    assert_eq!(stopped["stop"]["stop"], "confirmed_stopped", "{stopped}");
    assert!(chrono::Utc::now() >= restart2_deadline);
    ev.record("restart.deadline-stop-receipt", "journal", stopped);
    let r2_while_down = quiet(&mut cessation, "restart.deadline-without-server", &r2_files).await;
    ev.record(
        "restart.deadline-without-server",
        "fs",
        json!({"lines": r2_while_down}),
    );
    until_growing(&r1_files).await;
    ev.record(
        "restart.stop-pending-while-down",
        "fs",
        json!({"lines": r1_files.iter().map(|f| lines(f)).collect::<Vec<_>>()}),
    );
    let config = AppConfig::load_from_path(&home.join("config.toml")).unwrap();
    let server = start_isolated_server(&home, config).await;
    let (status, revoked) = call(&r1h, "system.health", &rid(), json!({})).await;
    assert_eq!(status, 401, "a restart revokes task credentials: {revoked}");
    let r1_token = support::renew(&http, &home, &r1.id).await;
    let r3_token = support::renew(&http, &home, &r3.id).await;
    tokens.extend([r1_token.clone(), r3_token.clone()]);
    let r1h = Http::task(port, &r1_token);
    let r3h = Http::task(port, &r3_token);
    let (status, after) = input(
        &r1h,
        &rid(),
        json!({"executionId": echo2, "sessionId": echo2_session, "data": "after\n", "closeInput": true}),
    )
    .await;
    ev.record(
        "restart.input-resent",
        "http",
        json!({"status": status, "body": after}),
    );
    assert_eq!(status, 200, "{after}");
    assert_eq!(after["data"]["sequence"], 4, "{after}");
    let echo2_done = settle(&r1h, &echo2).await;
    assert_eq!(echo2_done["data"]["state"], "succeeded", "{echo2_done}");
    assert_eq!(
        echo2_done["data"]["output"]["stdout"]["content"],
        "got:before\ngot:acked\ngot:planted\ngot:after\neof\n",
        "a resent sequence is applied once, a pending one before the next input"
    );
    let echo2_journal = journal(&home, &r1.id, "input", &echo2);
    ev.record("restart.input-journal", "journal", json!(echo2_journal));
    assert_eq!(
        echo2_journal
            .iter()
            .map(|r| r["inputSeq"].clone())
            .collect::<Vec<_>>(),
        vec![json!(1), json!(2), json!(3), json!(4)],
        "each sequence applied once"
    );
    let restart1_done = settle(&r1h, &restart1).await;
    ev.record("restart.cancel-resumed", "http", restart1_done.clone());
    assert_stopped(&restart1_done, "cancelled", "cancel");
    quiet(&mut cessation, "restart.cancel-resumed", &r1_files).await;
    let restart2_done = settled_row(&db, &restart2).await;
    ev.record("restart.expired", "db", restart2_done.clone());
    assert_row_stopped(&restart2_done, "expired", "deadline");
    let (status, blocked) = launch(&r3h, &rid(), third.clone()).await;
    ev.record(
        "restart.unconfirmed-cleanup",
        "http",
        json!({"status": status, "body": blocked}),
    );
    assert_eq!(status, 409, "{blocked}");
    assert_error(&blocked, "limit_exceeded");
    assert_eq!(blocked["error"]["details"]["limit"], "cleanup_unconfirmed");
    let (_, kept) = get_exec(&r3h, &residue, json!({})).await;
    assert_eq!(kept["data"]["state"], "unknown", "{kept}");
    assert_eq!(kept["data"]["cleanup"], "unconfirmed");

    server.stop().await;
    let _ = sentinel.kill();
    let _ = sentinel.wait();
    let started = Instant::now();
    while !supervisor_pids(&home).is_empty() && started.elapsed() < Duration::from_secs(15) {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let leftover = supervisor_pids(&home);
    for pid in &leftover {
        let _ = std::process::Command::new("/bin/kill")
            .args(["-9", pid])
            .status();
    }
    assert!(
        leftover.is_empty(),
        "idle Supervisors kept running: {leftover:?}"
    );

    let mut canaries = vec![SECRET, PROVIDER_KEY];
    canaries.extend(tokens.iter().map(String::as_str));
    let events: Vec<Value> = ev
        .events
        .iter()
        .map(|e| serde_json::from_str(&scrub(&e.to_string(), &canaries)).unwrap())
        .collect();
    let journals: String = std::fs::read_dir(home.join("sv"))
        .map(|dirs| {
            dirs.flatten()
                .filter_map(|d| std::fs::read_to_string(d.path().join("journal.jsonl")).ok())
                .flat_map(|j| {
                    j.lines()
                        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                        .map(|e| scrub(&e["r"].to_string(), &canaries) + "\n")
                        .collect::<Vec<_>>()
                })
                .collect()
        })
        .unwrap_or_default();
    let stops: Vec<Value> = sqlx::query_scalar::<_, String>(
        "SELECT json_object('executionId', id, 'mode', mode, 'state', state, 'stopReason', stop_reason, \
         'cleanup', cleanup, 'exitCode', exit_code, 'exitSignal', exit_signal, 'outputTruncated', output_truncated, \
         'stopEvidence', json(stop_evidence), 'inputSequence', input_sequence) \
         FROM command_executions WHERE stop_reason IS NOT NULL ORDER BY created_at",
    )
    .fetch_all(&db)
    .await
    .unwrap()
    .into_iter()
    .map(|row| serde_json::from_str(&row).unwrap())
    .collect();
    let catalog = rushdino_common::commands::Catalog::compiled();
    let manifest = json!({
        "scenario": "H09 process sessions and one stop path for every owned descendant (A07, A08, A10)",
        "commit": head_commit(),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "osVersion": String::from_utf8_lossy(&std::process::Command::new("/usr/bin/sw_vers").arg("-productVersion").output().unwrap().stdout).trim(),
        "backend": {"name": "process_supervisor", "policy": "seatbelt_label", "helperSha256": helper_sha},
        "toolchain": {"clang": clang, "sdk": sdk, "readRoots": read_roots},
        "model": "recorded OpenAI-compatible stream answering every admitted run with text (no live inference); every command is a direct request",
        "fixture": {"holdCSha256": sha(HOLD_C.as_bytes()), "holdBinarySha256": hold_sha},
        "catalogHash": catalog.hash(),
        "catalogVersion": catalog.catalog_version,
        "limits": {
            "outputMaxBytes": OUTPUT_MAX,
            "inputChunkMaxBytes": INPUT_CHUNK_MAX,
            "sessionInputMaxBytes": SESSION_INPUT_MAX,
            "activeProcessesPerTask": ACTIVE_MAX,
            "stopBoundMs": STOP_BOUND.as_millis() as u64,
        },
        "runtimeHome": "disposable tempdir ending in .rushdino, removed after the test",
        "plantedResidue": "while stopped: one fenced stop not yet delivered, one unknown execution with unconfirmed cleanup",
        "notExercised": "server heartbeat and sleep/resume bounds (owned by H15 #105 and H17 #107)",
        "events": events.len(),
        "stops": stops.len(),
    });
    let dir = support::write_evidence(
        "process_sessions",
        &manifest,
        &events,
        "cargo build -p rushdino-supervisor && cargo test -p rushdino-cli --test it process_sessions:: -- --nocapture\n",
        &[
            ("journal.jsonl", journals),
            (
                "cessation.jsonl",
                cessation.iter().map(|c| format!("{c}\n")).collect(),
            ),
            (
                "stops.jsonl",
                stops.iter().map(|s| format!("{s}\n")).collect(),
            ),
        ],
    );
    for file in std::fs::read_dir(&dir).unwrap().flatten() {
        let text = std::fs::read_to_string(file.path()).unwrap_or_default();
        for canary in &canaries {
            assert!(
                !text.contains(canary),
                "secret in {}",
                file.path().display()
            );
        }
    }
    eprintln!("evidence: {}", dir.display());
    let _ = db.close().await;
}
