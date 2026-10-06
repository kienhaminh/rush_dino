//! H15: recover and reconcile interrupted executions without replaying
//! effects (A15, A29). Production `build_app_with_state`, real migrations and
//! listeners, the real `rushdino` and `rushdino-supervisor` binaries, actual
//! Seatbelt domains, HMAC and task credentials. Crash points are durable
//! prefixes: Supervisors are SIGKILLed and the server's runtime is dropped,
//! then the database or a journal is rolled back to the state the crash
//! would have left, only while nothing RushDino runs. Evidence goes to
//! `$CARGO_TARGET_TMPDIR/execution_recovery/`.
//!
//! Failure modes this guards:
//! - a restarted Supervisor stops a running domain instead of adopting it,
//!   adopts a domain by PID, revives a domain that was stopping, or loses
//!   its output because the workload wrote into a pipe the dead owner held;
//! - an expired deadline or a stop requested while everything was down is
//!   not enforced when the domain is adopted;
//! - server loss is never detected, is detected outside its bound, or stops
//!   the domain; a stale server generation or another task's handle
//!   addresses a domain;
//! - startup relaunches a pending intent, marks a launched execution as
//!   never launched, or trusts a missing, corrupt or rebooted journal;
//! - a same-ID retry after a lost reply launches twice or returns another
//!   execution; a crash between task admission and queue entry replays the
//!   run or admits a second task;
//! - pre-crash task credentials keep working, or a cancelled task's
//!   credential is revived by a receipt replay;
//! - a task principal reconciles, a success claim without an authenticated
//!   clean exit is accepted, reconcile relaunches work, rewrites the
//!   original uncertainty, releases a process slot or the task while a
//!   member may act, or reports the task succeeded;
//! - a repeated reconcile is applied twice, a stale version or a changed
//!   payload under a used request ID is accepted;
//! - recovery artifacts expire while their recovery is open, or task spend
//!   held for an interrupted run drops to zero;
//! - an unrelated process or another task's domain is touched by recovery;
//! - credentials appear in evidence.
use crate::support;

use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use rushdino_common::{commands::CommandRequest, AppConfig};
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};
use support::{
    assert_error, cli_env, free_port, head_commit,
    process::{
        call, configure, create_project, developer_dir, envelope, get_exec, launch, lines, rid,
        scrub, sdk_path, settle, sha, supervisor_binary, supervisor_pids, tool, wait_run, Task,
        OUTPUT_MAX,
    },
    start_isolated_server, Evidence, Http, IsolatedServer, PROVIDER_KEY,
};

const SECRET: &str = "h15-operator-secret-3e9b";
const STOP_BOUND: Duration = Duration::from_secs(6);
const SERVER_LOSS_BOUND_MS: u64 = 6_000;
const MONITOR_SLACK_MS: u64 = 1_000;

/// `hold tree DIR TAG`: a root, a child, a setsid double-forked orphan and a
/// child in its own process group, all ignoring SIGTERM and SIGHUP, each
/// appending to `DIR/TAG-ROLE.txt`; the root also writes a line to stdout
/// per tick. `hold once DIR TAG`: appends one line and exits 0.
const HOLD_C: &str = r#"
#include <fcntl.h>
#include <signal.h>
#include <stdio.h>
#include <string.h>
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

static void tick(const char *dir, const char *tag, const char *role, int out) {
  for (long n = 0;; n++) {
    append(dir, tag, role, n);
    if (out) {
      char line[128];
      int len = snprintf(line, sizeof line, "%s %ld\n", tag, n);
      write(1, line, len);
    }
    usleep(50000);
  }
}

int main(int argc, char **argv) {
  if (argc < 4) return 2;
  const char *mode = argv[1], *dir = argv[2], *tag = argv[3];
  signal(SIGTERM, SIG_IGN);
  signal(SIGHUP, SIG_IGN);
  if (!strcmp(mode, "once")) {
    append(dir, tag, "once", 0);
    return 0;
  }
  if (!strcmp(mode, "tree")) {
    if (fork() == 0) {
      setpgid(0, 0);
      tick(dir, tag, "pgroup", 0);
    }
    if (fork() == 0) {
      if (fork() == 0) {
        setsid();
        if (fork() == 0) tick(dir, tag, "orphan", 0);
        _exit(0);
      }
      tick(dir, tag, "child", 0);
    }
    tick(dir, tag, "root", 1);
  }
  return 2;
}
"#;

/// Launches a process, then waits on it through a second host call that is
/// still in flight when the server goes away.
const SCRIPT: &str = r#"
const run = await rd.call("exec.process", {workspaceId: input.workspaceId, argv: input.argv, mode: "oneshot", timeoutMs: 600000});
rd.emit({child: run.executionId});
const waited = await rd.call("execution.wait", {executionId: run.executionId, cursor: 1000000, timeoutMs: 25000});
return waited.status;
"#;

const TREE_ROLES: [&str; 4] = ["root", "child", "orphan", "pgroup"];

const CHECKS: [&str; 13] = [
    "A15 a script losing its host with the server is stopped as host_lost, never relaunched; a completed rd.call keeps its receipt and an in-flight one is settled unknown, not replayed",
    "A15 server loss journaled within 6 s of the last valid contact; domains keep running",
    "A15 combined server and Supervisor loss: running domains adopted by label with their output, stopped on request",
    "A15 a stop pending or a deadline passed while nothing ran is enforced at adoption",
    "A15 a Supervisor killed mid-stop finishes the stop with its reason and never revives the domain",
    "A15 lost launch receipt recovered from the journal; same-ID retry returns it; no second prepare",
    "A15 intent without a prepare record fails as not launched only under an intact, older journal",
    "A15 prepare without members, a foreign boot and a corrupt journal stay unknown; only the last may still act",
    "A15 pre-start task credentials fail; the operator renews live tasks; a cancelled task gets none",
    "A15 a run rolled back before queue entry is failed at restart, never replayed, one task and run",
    "A29 only the operator reconciles; success needs an authenticated clean exit; no relaunch",
    "A29 replay, changed payload and stale versions; abandon keeps holds while a member may act",
    "A29 recovery evidence pinned until confirmed stop; held task spend unchanged; tasks await the agent",
];

/// Counts completions per task; a run whose objective holds `HANG` never
/// gets an answer, so its spend stays reserved when the server goes away.
#[derive(Clone, Default)]
struct Llm {
    calls: Arc<Mutex<Vec<String>>>,
    hung: Arc<AtomicUsize>,
}

impl Llm {
    fn calls_for(&self, task: &str) -> usize {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|body| current_request(body).contains(task))
            .count()
    }
}

fn current_request(body: &str) -> String {
    let request: Value = serde_json::from_str(body).unwrap();
    request["messages"]
        .as_array()
        .and_then(|messages| {
            messages
                .iter()
                .rev()
                .find(|message| message["role"] == "user")
        })
        .and_then(|message| message["content"].as_str())
        .unwrap_or_default()
        .to_owned()
}

async fn llm(
    axum::extract::State(llm): axum::extract::State<Llm>,
    body: String,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    llm.calls.lock().unwrap().push(body.clone());
    if current_request(&body).contains("HANG") {
        llm.hung.fetch_add(1, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_secs(3600)).await;
    }
    let chunk = json!({"choices": [{"index": 0, "delta": {"content": "done"}, "finish_reason": "stop"}],
        "usage": {"prompt_tokens": 10, "completion_tokens": 1, "total_tokens": 11}});
    format!("data: {chunk}\n\ndata: [DONE]\n\n").into_response()
}

/// A task with the admission request that created it, so the operator can
/// replay the admission to renew its credential.
struct Kept {
    task: Task,
    admission: Value,
}

async fn admit_kept(http: &Http, project: &str, _title: &str, objective: &str) -> Kept {
    let admission = json!({
        "protocolVersion": 1,
        "commandId": "exec.task",
        "contractVersion": 1,
        "requestId": rid(),
        "arguments": {
            "projectId": project,
            "conversationId": "desktop",
            "objective": objective,
            "mode": "reasoning",
        },
    });
    let (status, admitted) = http.post("/api/commands/v1/tasks", &admission).await;
    assert_eq!(status, 202, "{admitted}");
    Kept {
        task: Task {
            id: admitted["data"]["taskId"].as_str().unwrap().to_owned(),
            run: admitted["data"]["runId"].as_str().unwrap().to_owned(),
            token: admitted["data"]["credential"]["token"]
                .as_str()
                .unwrap()
                .to_owned(),
        },
        admission,
    }
}

/// Replays the operator's admission; the reply carries a fresh credential
/// only while the task can still act.
async fn renew(http: &Http, kept: &Kept) -> (u16, Value) {
    http.post("/api/commands/v1/tasks", &kept.admission).await
}

/// The renewed credential of a task that can still act.
async fn renewed(http: &Http, kept: &Kept, port: u16) -> Http {
    let (status, body) = renew(http, kept).await;
    assert_eq!(status, 202, "{body}");
    assert_eq!(body["replayed"], true, "{body}");
    assert_eq!(body["data"]["taskId"], kept.task.id.as_str());
    Http::task(port, body["data"]["credential"]["token"].as_str().unwrap())
}

fn tick_file(dir: &Path, tag: &str, role: &str) -> PathBuf {
    dir.join(format!("{tag}-{role}.txt"))
}

fn tree_files(dir: &Path, tag: &str) -> Vec<PathBuf> {
    TREE_ROLES.iter().map(|r| tick_file(dir, tag, r)).collect()
}

fn tree(hold: &Path, dir: &Path, tag: &str) -> Value {
    json!([hold.to_str().unwrap(), "tree", dir.to_str().unwrap(), tag])
}

fn once(hold: &Path, dir: &Path, tag: &str) -> Value {
    json!([hold.to_str().unwrap(), "once", dir.to_str().unwrap(), tag])
}

async fn until_growing(files: &[PathBuf]) {
    let started = Instant::now();
    loop {
        let before: Vec<usize> = files.iter().map(|f| lines(f)).collect();
        tokio::time::sleep(Duration::from_millis(300)).await;
        let after: Vec<usize> = files.iter().map(|f| lines(f)).collect();
        if before.iter().zip(&after).all(|(b, a)| a > b && *b > 0) {
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "writers never all ran: {files:?} {after:?}"
        );
    }
}

/// Files unchanged over a one-second window after a confirmed stop.
async fn quiet(cessation: &mut Vec<Value>, case: &str, files: &[PathBuf]) {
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
    tokio::time::sleep(Duration::from_secs(1)).await;
    let after = snapshot();
    cessation.push(json!({"case": case, "windowMs": 1000, "before": before, "after": after}));
    assert_eq!(before, after, "{case}: effects continued after the stop");
}

fn sv_home(home: &Path, task: &str) -> PathBuf {
    home.join("sv").join(&sha(task.as_bytes())[..16])
}

fn records(home: &Path, task: &str) -> Vec<Value> {
    std::fs::read_to_string(sv_home(home, task).join("journal.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .map(|entry| entry["r"].clone())
        .collect()
}

fn of(records: &[Value], kind: &str, execution: &str) -> Vec<Value> {
    records
        .iter()
        .filter(|r| r["kind"] == kind && r["execution"] == execution)
        .cloned()
        .collect()
}

fn kinds_after_last_generation(records: &[Value], execution: &str) -> Vec<String> {
    let start = records
        .iter()
        .rposition(|r| r["kind"] == "generation")
        .unwrap_or(0);
    records[start..]
        .iter()
        .filter(|r| r["execution"] == execution)
        .map(|r| r["kind"].as_str().unwrap_or_default().to_owned())
        .collect()
}

/// The PID of the Supervisor serving `task`, by its home in `ps`.
fn sv_pid(home: &Path, task: &str) -> Option<i32> {
    let needle = sv_home(home, task).display().to_string();
    let out = std::process::Command::new("/bin/ps")
        .args(["-axo", "pid=,args="])
        .output()
        .expect("ps");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .find(|l| l.contains("rushdino-supervisor") && l.contains(" serve ") && l.contains(&needle))
        .and_then(|l| l.split_whitespace().next()?.parse().ok())
}

fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only checks existence.
    unsafe { libc_kill(pid, 0) == 0 }
}

extern "C" {
    #[link_name = "kill"]
    fn libc_kill(pid: i32, signal: i32) -> i32;
}

async fn kill9(pid: i32) {
    // SAFETY: SIGKILL to a Supervisor this test found by its home.
    unsafe { libc_kill(pid, 9) };
    let started = Instant::now();
    while alive(pid) {
        assert!(started.elapsed() < Duration::from_secs(5), "{pid} survived");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn kill_supervisor(home: &Path, task: &str) -> i32 {
    let pid = sv_pid(home, task).expect("a Supervisor serves the task");
    kill9(pid).await;
    pid
}

/// Harness rescue by argv; never part of the contract under test.
fn rescue(pattern: &str) -> String {
    let out = std::process::Command::new("/usr/bin/pkill")
        .args(["-9", "-f", pattern])
        .output()
        .expect("pkill");
    format!("pkill -9 -f {pattern}: exit {:?}", out.status.code())
}

async fn row(db: &SqlitePool, id: &str) -> Value {
    let text: String = sqlx::query_scalar(
        "SELECT json_object('state', state, 'version', version, 'stopReason', stop_reason, \
         'cleanup', cleanup, 'launch', json(launch), 'stopEvidence', json(stop_evidence), \
         'outcome', outcome, 'domainId', domain_id) FROM command_executions WHERE id = ?",
    )
    .bind(id)
    .fetch_one(db)
    .await
    .unwrap();
    serde_json::from_str(&text).unwrap()
}

async fn settled_row(db: &SqlitePool, id: &str) -> Value {
    let started = Instant::now();
    loop {
        let row = row(db, id).await;
        if ["succeeded", "failed", "expired", "cancelled", "unknown"]
            .contains(&row["state"].as_str().unwrap())
        {
            return row;
        }
        assert!(
            started.elapsed() < Duration::from_secs(40),
            "{id} never settled: {row}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn scalar(db: &SqlitePool, sql: &str, bind: &str) -> i64 {
    sqlx::query_scalar(sql)
        .bind(bind)
        .fetch_one(db)
        .await
        .unwrap()
}

async fn prepares_of(home: &Path, task: &str, execution: &str) -> usize {
    of(&records(home, task), "prepare", execution).len()
}

/// Rewrites a Supervisor journal with `edit` applied to each record body,
/// re-sealing the hash chain with the task key. Used only to plant a
/// foreign host boot identity for the simulated reboot.
fn reseal(home: &Path, task: &str, edit: impl Fn(&mut serde_json::Map<String, Value>)) {
    let dir = sv_home(home, task);
    let key = std::fs::read(dir.join("supervisor.key")).unwrap();
    let text = std::fs::read_to_string(dir.join("journal.jsonl")).unwrap();
    let mut prev = String::new();
    let mut out = String::new();
    for line in text.lines() {
        let entry: Value = serde_json::from_str(line).unwrap();
        let mut body = entry["r"].as_object().unwrap().clone();
        edit(&mut body);
        body.insert("prev".into(), json!(prev));
        let body = Value::Object(body).to_string();
        let tag = rushdino_supervisor::protocol::mac(&key, body.as_bytes());
        out.push_str(&format!("{{\"r\":{body},\"mac\":\"{tag}\"}}\n"));
        prev = tag;
    }
    std::fs::write(dir.join("journal.jsonl"), out).unwrap();
}

/// Keeps the journal up to and including the first record matching `keep`.
fn truncate_journal(home: &Path, task: &str, keep: impl Fn(&Value) -> bool) {
    let path = sv_home(home, task).join("journal.jsonl");
    let text = std::fs::read_to_string(&path).unwrap();
    let mut out = String::new();
    for line in text.lines() {
        out.push_str(line);
        out.push('\n');
        let entry: Value = serde_json::from_str(line).unwrap();
        if keep(&entry["r"]) {
            break;
        }
    }
    std::fs::write(&path, out).unwrap();
}

/// Rolls an execution back to the moment before its launch receipt was
/// persisted: queued, no receipt, its invocation still open.
async fn lose_receipt(db: &SqlitePool, id: &str) {
    sqlx::query(
        "UPDATE command_executions SET state = 'queued', version = 1, launch = NULL, domain_id = NULL, \
         supervisor_boot = NULL, policy_sha256 = NULL, grant_sha256 = NULL, helper_sha256 = NULL, \
         exit_code = NULL, exit_signal = NULL, cleanup = NULL, stop_reason = NULL, stop_evidence = NULL, \
         stdout_bytes = 0, stderr_bytes = 0, settled_at = NULL WHERE id = ?",
    )
    .bind(id)
    .execute(db)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE command_invocations SET state = 'admitted', result = NULL, settled_at = NULL \
         WHERE invocation_id = (SELECT invocation_id FROM command_executions WHERE id = ?)",
    )
    .bind(id)
    .execute(db)
    .await
    .unwrap();
}

/// Supervisor frame probe with the task key: the reply to `body`.
fn probe(home: &Path, task: &str, body: Value) -> Value {
    let dir = sv_home(home, task);
    let key = std::fs::read(dir.join("supervisor.key")).unwrap();
    rushdino_supervisor::protocol::request(&dir.join("c"), &key, body, Duration::from_secs(5), None)
        .expect("probe reply")
}

async fn reconcile(http: &Http, request_id: &str, arguments: Value) -> (u16, Value) {
    call(http, "execution.reconcile", request_id, arguments).await
}

async fn task_view(http: &Http) -> Value {
    let (status, view) = call(http, "exec.task", &rid(), json!({"mode": "reasoning"})).await;
    assert_eq!(status, 200, "{view}");
    view["data"].clone()
}

async fn stdout_size(http: &Http, id: &str) -> u64 {
    let (status, got) = get_exec(http, id, json!({})).await;
    assert_eq!(status, 200, "{got}");
    got["data"]["output"]["stdout"]["sizeBytes"]
        .as_u64()
        .unwrap()
}

async fn spend(db: &SqlitePool, task: &str) -> Vec<Value> {
    sqlx::query_scalar::<_, String>(
        "SELECT json_object('status', status, 'estimatedCost', estimated_cost_micro_usd, \
         'estimatedTokens', estimated_tokens, 'actualCost', actual_cost_micro_usd) \
         FROM spend_ledger WHERE origin = 'task' AND source_id = ? ORDER BY created_at",
    )
    .bind(task)
    .fetch_all(db)
    .await
    .unwrap()
    .into_iter()
    .map(|r| serde_json::from_str(&r).unwrap())
    .collect()
}

async fn restart(home: &Path) -> IsolatedServer {
    let config = AppConfig::load_from_path(&home.join("config.toml")).unwrap();
    start_isolated_server(home, config).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn interrupted_executions_recover_and_reconcile_without_replay() {
    let mut ev = Evidence::default();
    let mut cessation: Vec<Value> = Vec::new();
    let mut rescues: Vec<String> = Vec::new();
    let recorded = Llm::default();
    let llm_base = support::serve(
        axum::Router::new()
            .route("/v1/chat/completions", axum::routing::post(llm))
            .with_state(recorded.clone()),
    )
    .await;
    let root_dir = tempfile::tempdir().expect("root");
    let root = root_dir.path().canonicalize().unwrap();
    let home = root.join(".rushdino");
    let project = root.join("project");
    std::fs::create_dir_all(project.join("out")).unwrap();
    std::fs::create_dir_all(project.join("bin")).unwrap();
    let project = project.canonicalize().unwrap();
    let out = project.join("out");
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
    let mut server = start_isolated_server(&home, config).await;
    let http = Http::new(port, Some(SECRET));
    let db = SqlitePool::connect(&format!("sqlite://{}", home.join("data.db").display()))
        .await
        .expect("observe db");
    let (alpha, ws) = create_project(&http, "alpha", &project).await;
    let mut tokens: Vec<String> = Vec::new();

    if !macos {
        let t = admit_kept(&http, &alpha, "unsupported", "idle").await;
        let (status, refused) = launch(
            &t.task.http(port),
            &rid(),
            json!({"workspaceId": ws, "argv": ["/usr/bin/true"], "mode": "oneshot"}),
        )
        .await;
        assert_eq!(status, 503, "{refused}");
        server.stop().await;
        support::write_evidence(
            "execution_recovery",
            &json!({"scenario": "H15", "commit": head_commit(), "os": std::env::consts::OS,
                    "result": "sandbox_unavailable on an unsupported host"}),
            &ev.events,
            "cargo test -p rushdino-cli --test it execution_recovery::\n",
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
    let mut sentinel = std::process::Command::new("/bin/sleep")
        .arg("900")
        .spawn()
        .expect("sentinel");
    let sentinel_pid = sentinel.id() as i32;

    let fresh = |title: &'static str, objective: &'static str| {
        let http = &http;
        let alpha = alpha.clone();
        async move { admit_kept(http, &alpha, title, objective).await }
    };
    let started = |status: u16, body: &Value| -> String {
        assert_eq!(status, 202, "{body}");
        assert_eq!(body["status"], "accepted", "{body}");
        body["executionId"].as_str().unwrap().to_owned()
    };
    let long = |argv: Value| json!({"workspaceId": ws, "argv": argv, "mode": "oneshot", "timeoutMs": 600_000});

    // --- Before the crash: one task per crash point, and a bystander task
    // whose domain must run through every recovery untouched.
    let s = fresh("bystander", "idle").await;
    wait_run(&http, &s.task.run).await;
    let (status, body) = launch(
        &s.task.http(port),
        &rid(),
        long(tree(&hold, &out, "bystander")),
    )
    .await;
    let bystander = started(status, &body);
    let bystander_files = tree_files(&out, "bystander");

    let t1 = fresh("adopt", "idle").await;
    wait_run(&http, &t1.task.run).await;
    let (status, body) = launch(
        &t1.task.http(port),
        &rid(),
        long(tree(&hold, &out, "adopt")),
    )
    .await;
    let adopt = started(status, &body);
    let adopt_files = tree_files(&out, "adopt");

    let t2 = fresh("pending cancel", "idle").await;
    wait_run(&http, &t2.task.run).await;
    let (status, body) = launch(
        &t2.task.http(port),
        &rid(),
        long(tree(&hold, &out, "pending")),
    )
    .await;
    let pending = started(status, &body);
    let pending_files = tree_files(&out, "pending");

    let t6 = fresh("receipt lost", "idle").await;
    wait_run(&http, &t6.task.run).await;
    let t6_rid = rid();
    let t6_args = long(tree(&hold, &out, "receipt"));
    let (status, body) = launch(&t6.task.http(port), &t6_rid, t6_args.clone()).await;
    let receipt_lost = started(status, &body);
    let receipt_files = tree_files(&out, "receipt");

    let t8 = fresh("reboot", "idle").await;
    wait_run(&http, &t8.task.run).await;
    let (status, body) = launch(
        &t8.task.http(port),
        &rid(),
        long(tree(&hold, &out, "reboot")),
    )
    .await;
    let reboot = started(status, &body);
    let reboot_files = tree_files(&out, "reboot");

    let t9 = fresh("corrupt journal", "idle").await;
    wait_run(&http, &t9.task.run).await;
    let (status, body) = launch(
        &t9.task.http(port),
        &rid(),
        long(tree(&hold, &out, "corrupt")),
    )
    .await;
    let corrupt = started(status, &body);
    let corrupt_files = tree_files(&out, "corrupt");

    for files in [
        &bystander_files,
        &adopt_files,
        &pending_files,
        &receipt_files,
        &reboot_files,
        &corrupt_files,
    ] {
        until_growing(files).await;
    }

    // Supervisor death during a stop: the restarted Supervisor finishes the
    // stop with its original reason and never adopts the domain.
    let t4 = fresh("mid stop", "idle").await;
    wait_run(&http, &t4.task.run).await;
    let t4h = t4.task.http(port);
    let (status, body) = launch(&t4h, &rid(), long(tree(&hold, &out, "midstop"))).await;
    let midstop = started(status, &body);
    let midstop_files = tree_files(&out, "midstop");
    until_growing(&midstop_files).await;
    let (status, cancelled) = call(
        &t4h,
        "execution.cancel",
        &rid(),
        json!({"executionId": midstop}),
    )
    .await;
    assert_eq!(status, 202, "{cancelled}");
    let started_at = Instant::now();
    while of(&records(&home, &t4.task.id), "stopping", &midstop).is_empty() {
        assert!(
            started_at.elapsed() < Duration::from_secs(5),
            "stop never journaled"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let killed = kill_supervisor(&home, &t4.task.id).await;
    ev.record(
        "midstop.supervisor-killed",
        "process",
        json!({"pid": killed, "during": "stopping"}),
    );
    let midstop_done = settle(&t4h, &midstop).await;
    ev.record("midstop.settled", "http", midstop_done.clone());
    assert_eq!(midstop_done["data"]["state"], "cancelled", "{midstop_done}");
    assert_eq!(midstop_done["data"]["stopReason"], "cancel");
    assert_eq!(midstop_done["data"]["cleanup"], "confirmed_stopped");
    let after = kinds_after_last_generation(&records(&home, &t4.task.id), &midstop);
    ev.record("midstop.journal", "journal", json!(after));
    assert!(
        !after.contains(&"adopted".to_owned()),
        "a stopping domain was revived: {after:?}"
    );
    let resumed = of(&records(&home, &t4.task.id), "stopped", &midstop);
    assert_eq!(resumed.last().unwrap()["reason"], "cancel", "{resumed:?}");
    quiet(&mut cessation, "midstop", &midstop_files).await;

    let t5 = fresh("never launched", "idle").await;
    wait_run(&http, &t5.task.run).await;
    let (status, body) = launch(&t5.task.http(port), &rid(), long(once(&hold, &out, "t5"))).await;
    let t5_first = started(status, &body);
    settle(&t5.task.http(port), &t5_first).await;

    let t7 = fresh("prepared only", "HANG idle").await;
    let (status, body) = launch(&t7.task.http(port), &rid(), long(once(&hold, &out, "t7"))).await;
    let prepared_only = started(status, &body);
    let t7_done = settle(&t7.task.http(port), &prepared_only).await;
    assert_eq!(t7_done["data"]["state"], "succeeded", "{t7_done}");
    let t7_effect = tick_file(&out, "t7", "once");
    assert_eq!(lines(&t7_effect), 1);
    let started_at = Instant::now();
    while spend(&db, &t7.task.id).await.is_empty() {
        assert!(
            started_at.elapsed() < Duration::from_secs(10),
            "no task spend was reserved"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let t10 = fresh("observation lost", "idle").await;
    wait_run(&http, &t10.task.run).await;
    let (status, body) = launch(&t10.task.http(port), &rid(), long(once(&hold, &out, "t10"))).await;
    let observed_lost = started(status, &body);
    let t10_done = settle(&t10.task.http(port), &observed_lost).await;
    assert_eq!(t10_done["data"]["state"], "succeeded", "{t10_done}");

    let t11 = fresh("queue entry", "idle").await;
    wait_run(&http, &t11.task.run).await;
    let t11_calls = recorded.calls_for(&t11.task.id);

    let tc = fresh("cancelled", "idle").await;
    wait_run(&http, &tc.task.run).await;
    let (status, aborted) = http
        .post(&format!("/api/runs/{}/abort", tc.task.run), &json!({}))
        .await;
    ev.record(
        "cancelled.abort",
        "http",
        json!({"status": status, "body": aborted}),
    );

    for kept in [&s, &t1, &t2, &t4, &t5, &t6, &t7, &t8, &t9, &t10, &t11, &tc] {
        tokens.push(kept.task.token.clone());
    }
    let adopt_stdout_before = stdout_size(&t1.task.http(port), &adopt).await;
    let spend_before = spend(&db, &t7.task.id).await;
    ev.record("cost.before-crash", "db", json!(spend_before));

    // Launched last, so its deadline passes only while nothing RushDino runs.
    let t3 = fresh("deadline", "idle").await;
    wait_run(&http, &t3.task.run).await;
    tokens.push(t3.task.token.clone());
    let (status, body) = launch(
        &t3.task.http(port),
        &rid(),
        json!({"workspaceId": ws, "argv": tree(&hold, &out, "deadline"), "mode": "oneshot", "timeoutMs": 20_000}),
    )
    .await;
    let deadline = started(status, &body);
    let deadline_at = chrono::DateTime::parse_from_rfc3339(
        body["data"]["limits"]["deadlineAt"].as_str().unwrap(),
    )
    .unwrap();
    let deadline_files = tree_files(&out, "deadline");
    until_growing(&deadline_files).await;

    // A script whose first rd.call launched a process and whose second is
    // still waiting when the server goes away.
    let t12 = fresh("script host loss", "idle").await;
    wait_run(&http, &t12.task.run).await;
    tokens.push(t12.task.token.clone());
    let (status, body) = call(
        &t12.task.http(port),
        "exec.script",
        &rid(),
        json!({"source": SCRIPT, "input": {"workspaceId": ws, "argv": tree(&hold, &out, "scripted")}}),
    )
    .await;
    let scripted = started(status, &body);
    let scripted_files = tree_files(&out, "scripted");
    until_growing(&scripted_files).await;
    let started_at = Instant::now();
    let (first_child, waiting_request) = loop {
        let calls: Vec<(i64, String, String, Option<String>)> = sqlx::query_as(
            "SELECT sequence, request_id, status, child_execution_id FROM command_script_calls \
             WHERE execution_id = ? ORDER BY sequence",
        )
        .bind(&scripted)
        .fetch_all(&db)
        .await
        .unwrap();
        if calls.len() == 2 && calls[0].2 != "pending" && calls[1].2 == "pending" {
            break (
                calls[0].3.clone().expect("child execution"),
                calls[1].1.clone(),
            );
        }
        assert!(
            started_at.elapsed() < Duration::from_secs(20),
            "script never reached its wait: {calls:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    ev.record(
        "script.before-loss",
        "db",
        json!({"script": scripted, "child": first_child, "waitingRequest": waiting_request}),
    );

    // --- Server loss: the Supervisor notices within its bound and keeps
    // the domain running; nothing is stopped by owner loss.
    let lost_at = chrono::Utc::now().timestamp_millis() as u64;
    server.stop().await;
    let started_at = Instant::now();
    let absent = loop {
        let found = records(&home, &s.task.id)
            .into_iter()
            .find(|r| r["kind"] == "server_absent" && r["atMs"].as_u64().unwrap_or(0) >= lost_at);
        if let Some(found) = found {
            break found;
        }
        assert!(
            started_at.elapsed() < Duration::from_millis(SERVER_LOSS_BOUND_MS + 4_000),
            "server loss never detected"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    ev.record("heartbeat.server-absent", "journal", absent.clone());
    let detected = absent["atMs"].as_u64().unwrap() - absent["lastContactMs"].as_u64().unwrap();
    assert!(
        (SERVER_LOSS_BOUND_MS..=SERVER_LOSS_BOUND_MS + MONITOR_SLACK_MS).contains(&detected),
        "detected {detected} ms after the last valid contact: {absent}"
    );
    until_growing(&adopt_files).await;
    until_growing(&bystander_files).await;

    // --- Combined loss: every Supervisor of an interrupted task dies too.
    for task in [&t1, &t2, &t3, &t6, &t8, &t9] {
        let task: &Kept = task;
        let pid = kill_supervisor(&home, &task.task.id).await;
        ev.record(
            "combined-loss.supervisor-killed",
            "process",
            json!({"task": task.task.id, "pid": pid}),
        );
    }
    for files in [
        &adopt_files,
        &pending_files,
        &deadline_files,
        &receipt_files,
    ] {
        until_growing(files).await;
    }
    let adopt_domain = row(&db, &adopt).await["domainId"]
        .as_str()
        .unwrap()
        .to_owned();
    let adopt_stdout = sv_home(&home, &t1.task.id)
        .join("d")
        .join(&adopt_domain)
        .join("stdout");
    let raw_before = std::fs::metadata(&adopt_stdout).map_or(0, |m| m.len());
    tokio::time::sleep(Duration::from_millis(500)).await;
    let raw_after = std::fs::metadata(&adopt_stdout).map_or(0, |m| m.len());
    ev.record(
        "combined-loss.output",
        "fs",
        json!({"stdoutBytesBefore": raw_before, "stdoutBytesAfter": raw_after}),
    );
    assert!(raw_after > raw_before, "output stopped with its owner");

    // Durable prefixes of each crash point, planted while nothing runs.
    sqlx::query(
        "UPDATE command_executions SET state = 'cancel_requested', version = version + 1, \
         stop_reason = 'cancel', cleanup = 'stopping', stop_requested_at = ? WHERE id = ?",
    )
    .bind(chrono::Utc::now().to_rfc3339())
    .bind(&pending)
    .execute(&db)
    .await
    .unwrap();

    lose_receipt(&db, &receipt_lost).await;

    let t5_rid = rid();
    let t5_args = long(once(&hold, &out, "t5-planted"));
    let intent = format!("exe_{}", uuid::Uuid::new_v4().simple());
    let invocation = uuid::Uuid::new_v4().to_string();
    let mut t5_request: CommandRequest =
        serde_json::from_value(envelope("exec.process", &t5_rid, t5_args.clone())).unwrap();
    t5_request.task_id = Some(t5.task.id.clone());
    let now = chrono::Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT INTO command_invocations (task_id, request_id, invocation_id, command_id, \
         contract_version, payload_digest, principal, state, created_at) \
         VALUES (?, ?, ?, 'exec.process', 1, ?, 'task', 'admitted', ?)",
    )
    .bind(&t5.task.id)
    .bind(&t5_rid)
    .bind(&invocation)
    .bind(t5_request.payload_digest())
    .bind(&now)
    .execute(&db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO command_executions (id, task_id, invocation_id, request_id, kind, state, \
         workspace_id, argv, cwd, env_names, timeout_ms, deadline_at, output_max_bytes, server_boot, \
         created_at, updated_at) VALUES (?, ?, ?, ?, 'process', 'queued', ?, ?, '', '[]', 600000, ?, ?, \
         'crashed-boot', ?, ?)",
    )
    .bind(&intent)
    .bind(&t5.task.id)
    .bind(&invocation)
    .bind(&t5_rid)
    .bind(&ws)
    .bind(t5_args["argv"].to_string())
    .bind((chrono::Utc::now() + chrono::Duration::minutes(10)).to_rfc3339())
    .bind(OUTPUT_MAX as i64)
    .bind(&now)
    .bind(&now)
    .execute(&db)
    .await
    .unwrap();

    if let Some(pid) = sv_pid(&home, &t7.task.id) {
        kill9(pid).await;
    }
    lose_receipt(&db, &prepared_only).await;
    let t7_prepare = prepared_only.clone();
    truncate_journal(&home, &t7.task.id, |r| {
        r["kind"] == "prepare" && r["execution"] == t7_prepare.as_str()
    });

    rescues.push(rescue(&format!("{} reboot", out.display())));
    let reboot_prepare = reboot.clone();
    reseal(&home, &t8.task.id, |body| {
        if body.get("execution").and_then(Value::as_str) == Some(reboot_prepare.as_str())
            || body.get("kind").and_then(Value::as_str) == Some("generation")
        {
            body.insert("boot".into(), json!("00000000-0000-0000-0000-000000000000"));
        }
    });

    let corrupt_journal = sv_home(&home, &t9.task.id).join("journal.jsonl");
    let mut bytes = std::fs::read(&corrupt_journal).unwrap();
    let at = bytes.iter().position(|b| *b == b'"').unwrap() + 3;
    bytes[at] ^= 0x01;
    std::fs::write(&corrupt_journal, bytes).unwrap();

    sqlx::query(
        "UPDATE command_executions SET state = 'unknown', version = version + 1, \
         launch = json_set(launch, '$.observation', 'lost'), exit_code = NULL, exit_signal = NULL, \
         cleanup = NULL, stop_evidence = NULL WHERE id = ?",
    )
    .bind(&observed_lost)
    .execute(&db)
    .await
    .unwrap();
    sqlx::query("UPDATE command_tasks SET interrupted_at = ? WHERE id = ?")
        .bind(chrono::Utc::now().to_rfc3339())
        .bind(&t10.task.id)
        .execute(&db)
        .await
        .unwrap();

    sqlx::query(
        "UPDATE runtime_runs SET state = 'queued', started_at = NULL, completed_at = NULL, \
         output_text = NULL, error = NULL, reason = NULL WHERE id = ?",
    )
    .bind(&t11.task.run)
    .execute(&db)
    .await
    .unwrap();
    ev.record(
        "combined-loss.planted",
        "db",
        json!({
            "pendingCancel": pending, "receiptLost": receipt_lost, "intentOnly": intent,
            "preparedOnly": prepared_only, "simulatedReboot": reboot, "corruptJournal": corrupt,
            "observationLost": observed_lost, "queueEntryRun": t11.task.run,
            "deadlineAt": deadline_at.to_rfc3339(),
        }),
    );
    let wait_for = (deadline_at.with_timezone(&chrono::Utc) + chrono::Duration::seconds(1)
        - chrono::Utc::now())
    .to_std()
    .unwrap_or_default();
    tokio::time::sleep(wait_for).await;
    until_growing(&deadline_files).await;
    ev.record(
        "combined-loss.deadline-without-owner",
        "fs",
        json!({"lines": deadline_files.iter().map(|f| lines(f)).collect::<Vec<_>>(),
               "note": "no bound is claimed while no RushDino process runs"}),
    );

    // --- Restart.
    server = restart(&home).await;
    let (status, refused) = call(&t1.task.http(port), "system.health", &rid(), json!({})).await;
    ev.record(
        "credentials.pre-crash-token",
        "http",
        json!({"status": status, "body": refused}),
    );
    assert_eq!(status, 401, "{refused}");
    assert_error(&refused, "unauthenticated");
    let (status, dead) = renew(&http, &tc).await;
    ev.record(
        "credentials.cancelled-not-revived",
        "http",
        json!({"status": status, "body": dead}),
    );
    assert_eq!(dead["data"]["credential"], Value::Null, "{dead}");
    assert_eq!(dead["data"]["state"], "cancelled", "{dead}");

    let (status, queued) = renew(&http, &t11).await;
    ev.record(
        "admission.queue-entry-crash",
        "http",
        json!({"status": status, "body": queued}),
    );
    assert_eq!(queued["data"]["taskId"], t11.task.id.as_str());
    assert_eq!(queued["data"]["runId"], t11.task.run.as_str());
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) FROM command_tasks WHERE run_id = ?",
            &t11.task.run
        )
        .await,
        1
    );
    let started_at = Instant::now();
    loop {
        let state: String = sqlx::query_scalar("SELECT state FROM runtime_runs WHERE id = ?")
            .bind(&t11.task.run)
            .fetch_one(&db)
            .await
            .unwrap();
        if state == "failed" {
            break;
        }
        assert!(
            started_at.elapsed() < Duration::from_secs(10),
            "run stayed {state}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(
        recorded.calls_for(&t11.task.id),
        t11_calls,
        "the interrupted run was replayed"
    );

    // Adoption of a domain whose server and Supervisor both died.
    let t1h = renewed(&http, &t1, port).await;
    let (status, adopted) = get_exec(&t1h, &adopt, json!({})).await;
    ev.record("adopt.after-restart", "http", adopted.clone());
    assert_eq!(status, 200, "{adopted}");
    assert_eq!(adopted["data"]["state"], "running", "{adopted}");
    let t1_records = records(&home, &t1.task.id);
    let adoption = of(&t1_records, "adopted", &adopt);
    ev.record("adopt.journal", "journal", json!(adoption));
    assert_eq!(adoption.len(), 1, "{t1_records:?}");
    assert!(
        adoption[0]["members"].as_u64().unwrap() >= 4,
        "{adoption:?}"
    );
    assert_eq!(prepares_of(&home, &t1.task.id, &adopt).await, 1);
    let started_at = Instant::now();
    while stdout_size(&t1h, &adopt).await <= adopt_stdout_before {
        assert!(
            started_at.elapsed() < Duration::from_secs(10),
            "adopted output never resumed"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let started_at = Instant::now();
    let present = loop {
        if let Some(found) = records(&home, &s.task.id)
            .into_iter()
            .find(|r| r["kind"] == "server_present")
        {
            break found;
        }
        assert!(
            started_at.elapsed() < Duration::from_secs(10),
            "server return never journaled"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    ev.record("heartbeat.server-present", "journal", present);

    // Stale and cross-task handles address nothing.
    let stale = probe(
        &home,
        &t1.task.id,
        json!({"type": "stop", "task": t1.task.id, "server_gen": 1, "execution": adopt, "reason": "cancel"}),
    );
    let cross = probe(
        &home,
        &t1.task.id,
        json!({"type": "stop", "task": s.task.id, "server_gen": 1, "execution": bystander, "reason": "cancel"}),
    );
    ev.record(
        "handles.stale-and-cross-task",
        "supervisor",
        json!({"stale": stale, "cross": cross}),
    );
    assert_eq!(stale["error"], "stale-generation", "{stale}");
    assert_eq!(cross["error"], "cross-task", "{cross}");
    assert_eq!(
        get_exec(&t1h, &adopt, json!({})).await.1["data"]["state"],
        "running"
    );

    let (status, cancel) = call(
        &t1h,
        "execution.cancel",
        &rid(),
        json!({"executionId": adopt}),
    )
    .await;
    assert_eq!(status, 202, "{cancel}");
    let started_at = Instant::now();
    let adopt_done = settle(&t1h, &adopt).await;
    ev.record(
        "adopt.cancelled",
        "http",
        json!({"elapsedMs": started_at.elapsed().as_millis() as u64, "done": adopt_done}),
    );
    assert!(started_at.elapsed() < STOP_BOUND + Duration::from_secs(2));
    assert_eq!(adopt_done["data"]["state"], "cancelled", "{adopt_done}");
    assert_eq!(adopt_done["data"]["cleanup"], "confirmed_stopped");
    quiet(&mut cessation, "adopt", &adopt_files).await;

    let pending_done = settled_row(&db, &pending).await;
    ev.record("adopt.pending-cancel", "db", pending_done.clone());
    assert_eq!(pending_done["state"], "cancelled", "{pending_done}");
    assert_eq!(pending_done["stopReason"], "cancel");
    assert_eq!(pending_done["cleanup"], "confirmed_stopped");
    quiet(&mut cessation, "pending-cancel", &pending_files).await;

    let deadline_done = settled_row(&db, &deadline).await;
    ev.record("adopt.expired", "db", deadline_done.clone());
    assert_eq!(deadline_done["state"], "expired", "{deadline_done}");
    assert_eq!(deadline_done["stopReason"], "deadline");
    let deadline_journal = kinds_after_last_generation(&records(&home, &t3.task.id), &deadline);
    ev.record("adopt.expired-journal", "journal", json!(deadline_journal));
    assert_eq!(
        deadline_journal.first().map(String::as_str),
        Some("adopted")
    );
    assert!(
        deadline_journal.contains(&"stopping".to_owned()),
        "{deadline_journal:?}"
    );
    quiet(&mut cessation, "deadline", &deadline_files).await;

    // Launched, but the receipt was lost: recovered, never relaunched.
    let t6h = renewed(&http, &t6, port).await;
    let receipt_row = settled_or_running(&db, &receipt_lost).await;
    ev.record("receipt-lost.recovered", "db", receipt_row.clone());
    assert_eq!(receipt_row["state"], "running", "{receipt_row}");
    assert_eq!(
        receipt_row["launch"]["outcome"], "launched",
        "{receipt_row}"
    );
    let (status, retried) = launch(&t6h, &t6_rid, t6_args.clone()).await;
    ev.record(
        "receipt-lost.same-id-retry",
        "http",
        json!({"status": status, "body": retried}),
    );
    assert_eq!(retried["executionId"], receipt_lost.as_str(), "{retried}");
    assert_eq!(retried["replayed"], true, "{retried}");
    assert_eq!(prepares_of(&home, &t6.task.id, &receipt_lost).await, 1);
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) FROM command_executions WHERE task_id = ?",
            &t6.task.id
        )
        .await,
        1
    );
    call(
        &t6h,
        "execution.cancel",
        &rid(),
        json!({"executionId": receipt_lost}),
    )
    .await;
    let receipt_done = settle(&t6h, &receipt_lost).await;
    assert_eq!(receipt_done["data"]["state"], "cancelled", "{receipt_done}");
    quiet(&mut cessation, "receipt-lost", &receipt_files).await;

    // Intent committed, never prepared: the intact journal proves it.
    let t5h = renewed(&http, &t5, port).await;
    let intent_row = settled_row(&db, &intent).await;
    ev.record("intent-only.settled", "db", intent_row.clone());
    assert_eq!(intent_row["state"], "failed", "{intent_row}");
    assert_eq!(
        intent_row["launch"]["outcome"], "not_launched",
        "{intent_row}"
    );
    assert_eq!(intent_row["cleanup"], "confirmed_stopped");
    let (status, retried) = launch(&t5h, &t5_rid, t5_args.clone()).await;
    ev.record(
        "intent-only.same-id-retry",
        "http",
        json!({"status": status, "body": retried}),
    );
    assert_eq!(retried["replayed"], true, "{retried}");
    assert_eq!(retried["executionId"], intent.as_str(), "{retried}");
    assert_eq!(prepares_of(&home, &t5.task.id, &intent).await, 0);
    assert_eq!(lines(&tick_file(&out, "t5-planted", "once")), 0);

    // Prepared, spawn and exit records lost with the Supervisor: it ran
    // and ended unobserved, so its effects are unknown.
    let t7h = renewed(&http, &t7, port).await;
    let t7_row = settled_row(&db, &prepared_only).await;
    ev.record("prepared-only.settled", "db", t7_row.clone());
    assert_eq!(t7_row["state"], "unknown", "{t7_row}");
    assert_eq!(t7_row["cleanup"], "confirmed_stopped", "{t7_row}");
    assert_eq!(t7_row["stopEvidence"]["ended"], "unobserved", "{t7_row}");
    assert_eq!(lines(&t7_effect), 1, "never relaunched");
    assert_eq!(prepares_of(&home, &t7.task.id, &prepared_only).await, 1);

    // Simulated host reboot: old handles address nothing, effects unknown.
    let reboot_row = settled_row(&db, &reboot).await;
    ev.record("reboot.settled", "db", reboot_row.clone());
    assert_eq!(reboot_row["state"], "unknown", "{reboot_row}");
    assert_eq!(reboot_row["cleanup"], "confirmed_stopped", "{reboot_row}");
    assert_eq!(
        reboot_row["stopEvidence"]["ended"], "host_rebooted",
        "{reboot_row}"
    );

    // Corrupt journal: ownership cannot be verified, uncertainty and holds stay.
    let t9h = renewed(&http, &t9, port).await;
    let corrupt_row = settled_row(&db, &corrupt).await;
    ev.record("corrupt.settled", "db", corrupt_row.clone());
    assert_eq!(corrupt_row["state"], "unknown", "{corrupt_row}");
    assert_ne!(corrupt_row["cleanup"], "confirmed_stopped", "{corrupt_row}");
    until_growing(&corrupt_files).await;
    let t9_view = task_view(&t9h).await;
    ev.record("corrupt.task", "http", t9_view.clone());
    assert_eq!(t9_view["state"], "unknown", "{t9_view}");
    let (status, blocked) = launch(&t9h, &rid(), long(once(&hold, &out, "t9-more"))).await;
    ev.record(
        "corrupt.launch-refused",
        "http",
        json!({"status": status, "body": blocked}),
    );
    assert_eq!(status, 409, "{blocked}");
    assert_error(&blocked, "task_inactive");
    assert_eq!(lines(&tick_file(&out, "t9-more", "once")), 0);

    // The script lost its host bridge with the server: its worker is
    // stopped, never relaunched, and each rd.call child is settled from
    // its own receipt instead of being replayed.
    let t12h = renewed(&http, &t12, port).await;
    let scripted_row = settled_row(&db, &scripted).await;
    ev.record("script.settled", "db", scripted_row.clone());
    assert_eq!(scripted_row["state"], "failed", "{scripted_row}");
    assert_eq!(scripted_row["stopReason"], "host_lost", "{scripted_row}");
    assert_eq!(
        scripted_row["cleanup"], "confirmed_stopped",
        "{scripted_row}"
    );
    let (status, described) = get_exec(&t12h, &scripted, json!({})).await;
    ev.record("script.outcome", "http", described.clone());
    assert_eq!(status, 200, "{described}");
    let outcome = &described["data"]["script"];
    assert_eq!(outcome["completion"], "interrupted", "{described}");
    let children = outcome["children"].as_array().unwrap();
    assert_eq!(children.len(), 2, "{described}");
    assert_eq!(children[0]["status"], "accepted", "{described}");
    assert_eq!(children[0]["executionId"], first_child.as_str());
    assert_eq!(children[1]["status"], "unknown", "{described}");
    assert_eq!(children[1]["requestId"], waiting_request.as_str());
    assert_eq!(
        children[1]["recovered"], "interrupted_without_receipt",
        "{described}"
    );
    assert_eq!(outcome["pendingChildren"], 0, "{described}");
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) FROM command_invocations WHERE request_id = ?",
            &waiting_request
        )
        .await,
        1,
        "the in-flight child was replayed"
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) FROM command_executions WHERE task_id = ?",
            &t12.task.id
        )
        .await,
        2,
        "the script or its child was launched again"
    );
    assert_eq!(prepares_of(&home, &t12.task.id, &scripted).await, 1);
    let child_row = row(&db, &first_child).await;
    ev.record("script.child-after-loss", "db", child_row.clone());
    assert_eq!(
        child_row["state"], "running",
        "the child process was adopted: {child_row}"
    );
    assert_eq!(
        task_view(&t12h).await["state"],
        "unknown",
        "a child may still act"
    );
    let (status, refused) =
        call(&t12h, "exec.script", &rid(), json!({"source": "return 1;"})).await;
    assert_eq!(status, 409, "{refused}");
    assert_error(&refused, "task_inactive");
    call(
        &t12h,
        "execution.cancel",
        &rid(),
        json!({"executionId": first_child}),
    )
    .await;
    let child_done = settle(&t12h, &first_child).await;
    assert_eq!(child_done["data"]["state"], "cancelled", "{child_done}");
    quiet(&mut cessation, "script-child", &scripted_files).await;
    assert_eq!(task_view(&t12h).await["state"], "awaiting_agent");

    // Tasks whose children are all stopped wait for the agent.
    let t7_view = task_view(&t7h).await;
    ev.record("prepared-only.task", "http", t7_view.clone());
    assert_eq!(t7_view["state"], "awaiting_agent", "{t7_view}");
    let (status, refused) = launch(&t7h, &rid(), long(once(&hold, &out, "t7-more"))).await;
    assert_eq!(status, 409, "{refused}");
    assert_error(&refused, "task_inactive");
    let (status, observed) = get_exec(&t7h, &prepared_only, json!({})).await;
    assert_eq!(status, 200, "observation stays open: {observed}");

    // Recovery evidence is pinned while the recovery is open.
    let pins: Vec<Value> = sqlx::query_scalar::<_, String>(
        "SELECT json_object('artifactId', p.artifact_id, 'reference', p.reference, 'released', p.released_at) \
         FROM command_artifact_pins p JOIN command_artifacts a ON a.id = p.artifact_id \
         WHERE p.kind = 'recovery' AND a.task_id = ?",
    )
    .bind(&t7.task.id)
    .fetch_all(&db)
    .await
    .unwrap()
    .into_iter()
    .map(|p| serde_json::from_str(&p).unwrap())
    .collect();
    ev.record("pins.open", "db", json!(pins));
    assert_eq!(pins.len(), 1, "{pins:?}");
    assert_eq!(pins[0]["reference"], prepared_only.as_str());
    assert_eq!(pins[0]["released"], Value::Null);
    let recovery_artifact = pins[0]["artifactId"].as_str().unwrap().to_owned();
    let (status, artifact) = call(
        &t7h,
        "artifact.get",
        &rid(),
        json!({"artifactId": recovery_artifact}),
    )
    .await;
    assert_eq!(status, 200, "{artifact}");

    // --- execution.reconcile: operator only, evidence-checked, append-only.
    let (status, denied) = reconcile(
        &t7h,
        &rid(),
        json!({"executionId": prepared_only, "expectedVersion": 1, "disposition": "abandoned",
               "evidence": [{"kind": "supervisor"}]}),
    )
    .await;
    ev.record(
        "reconcile.task-principal",
        "http",
        json!({"status": status, "body": denied}),
    );
    assert_error(&denied, "unknown_command");
    let t7_version = get_exec(&t7h, &prepared_only, json!({})).await.1["data"]["version"]
        .as_i64()
        .unwrap();
    let (status, unsupported) = reconcile(
        &http,
        &rid(),
        json!({"executionId": prepared_only, "expectedVersion": t7_version,
               "disposition": "confirmed_success", "evidence": [{"kind": "supervisor"}]}),
    )
    .await;
    ev.record(
        "reconcile.unsupported-success",
        "http",
        json!({"status": status, "body": unsupported}),
    );
    assert_eq!(status, 409, "{unsupported}");
    assert_error(&unsupported, "evidence_insufficient");

    let args_file = root.join("reconcile-t7.json");
    std::fs::write(
        &args_file,
        json!({"executionId": prepared_only, "expectedVersion": t7_version,
               "disposition": "confirmed_failure",
               "evidence": [{"kind": "supervisor"}, {"kind": "artifact", "artifactId": recovery_artifact}],
               "note": "ran once; exit unobserved"})
        .to_string(),
    )
    .unwrap();
    let request = rid();
    let cli_args = [
        "execution",
        "reconcile",
        "--args-file",
        args_file.to_str().unwrap(),
        "--request-id",
        &request,
    ];
    let first = cli_env(&home, &[], &cli_args).await;
    ev.cli("reconcile.cli", &cli_args, &first);
    let first = first.envelope();
    assert_eq!(first["status"], "succeeded", "{first}");
    let data = &first["data"];
    assert_eq!(data["state"], "failed", "{first}");
    assert_eq!(data["outcome"], "confirmed_failure");
    assert_eq!(data["previous"]["state"], "unknown");
    assert_eq!(data["previous"]["launch"], t7_row["launch"]);
    assert_eq!(data["taskState"], "awaiting_agent", "{first}");
    let replay = cli_env(&home, &[], &cli_args).await;
    ev.cli("reconcile.cli-replay", &cli_args, &replay);
    let replay = replay.envelope();
    assert_eq!(
        replay["data"]["reconciliationId"], data["reconciliationId"],
        "{replay}"
    );
    assert_eq!(replay["replayed"], true, "{replay}");
    let (status, conflict) = reconcile(
        &http,
        &request,
        json!({"executionId": prepared_only, "expectedVersion": t7_version,
               "disposition": "abandoned", "evidence": [{"kind": "supervisor"}]}),
    )
    .await;
    assert_eq!(status, 409, "{conflict}");
    assert_error(&conflict, "request_conflict");
    for version in [t7_version, t7_version + 1] {
        let (status, stale) = reconcile(
            &http,
            &rid(),
            json!({"executionId": prepared_only, "expectedVersion": version,
                   "disposition": "abandoned", "evidence": [{"kind": "supervisor"}]}),
        )
        .await;
        ev.record(
            "reconcile.stale",
            "http",
            json!({"status": status, "body": stale}),
        );
        assert_eq!(status, 409, "{stale}");
        assert_error(&stale, "execution_stale");
    }
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) FROM command_execution_reconciliations WHERE execution_id = ?",
            &prepared_only
        )
        .await,
        1
    );
    assert_eq!(lines(&t7_effect), 1, "reconcile relaunched work");
    assert_eq!(prepares_of(&home, &t7.task.id, &prepared_only).await, 1);
    let released: Option<String> = sqlx::query_scalar(
        "SELECT released_at FROM command_artifact_pins WHERE artifact_id = ? AND kind = 'recovery'",
    )
    .bind(&recovery_artifact)
    .fetch_one(&db)
    .await
    .unwrap();
    assert!(released.is_some(), "settled recovery keeps its pin open");
    let spend_after = spend(&db, &t7.task.id).await;
    ev.record(
        "cost.after-reconcile",
        "db",
        json!({"before": spend_before, "after": spend_after, "recorded": data["cost"]}),
    );
    assert_eq!(spend_after.len(), spend_before.len());
    for (before, after) in spend_before.iter().zip(&spend_after) {
        assert!(
            ["reserved", "unknown"].contains(&after["status"].as_str().unwrap()),
            "{after}"
        );
        assert_eq!(
            before["estimatedCost"], after["estimatedCost"],
            "held spend changed"
        );
        assert_eq!(
            after["actualCost"],
            Value::Null,
            "missing usage settled as zero"
        );
    }
    assert!(
        data["cost"]["heldReservations"].as_u64().unwrap() >= 1,
        "{first}"
    );

    // Supported success: the Supervisor holds an authenticated clean exit.
    let t10h = renewed(&http, &t10, port).await;
    let t10_version = get_exec(&t10h, &observed_lost, json!({})).await.1["data"]["version"]
        .as_i64()
        .unwrap();
    let (status, success) = reconcile(
        &http,
        &rid(),
        json!({"executionId": observed_lost, "expectedVersion": t10_version,
               "disposition": "confirmed_success", "evidence": [{"kind": "supervisor"}]}),
    )
    .await;
    ev.record(
        "reconcile.supported-success",
        "http",
        json!({"status": status, "body": success}),
    );
    assert_eq!(status, 200, "{success}");
    assert_eq!(success["data"]["state"], "succeeded");
    assert_eq!(success["data"]["outcome"], "confirmed_success");
    assert_eq!(success["data"]["taskState"], "awaiting_agent", "{success}");
    assert_eq!(task_view(&t10h).await["state"], "awaiting_agent");
    assert_eq!(lines(&tick_file(&out, "t10", "once")), 1);

    // Abandon after a host reboot: stopped, so its hold is released.
    let reboot_version = row(&db, &reboot).await["version"].as_i64().unwrap();
    let (status, abandoned) = reconcile(
        &http,
        &rid(),
        json!({"executionId": reboot, "expectedVersion": reboot_version,
               "disposition": "abandoned", "evidence": [{"kind": "stop_evidence"}]}),
    )
    .await;
    ev.record(
        "reconcile.abandon-rebooted",
        "http",
        json!({"status": status, "body": abandoned}),
    );
    assert_eq!(status, 200, "{abandoned}");
    assert_eq!(abandoned["data"]["state"], "failed");
    assert_eq!(abandoned["data"]["outcome"], "abandoned_unknown");
    assert_eq!(abandoned["data"]["processMayAct"], false);

    // Abandon while members may act: history kept, holds kept.
    let corrupt_version = row(&db, &corrupt).await["version"].as_i64().unwrap();
    let (status, refused) = reconcile(
        &http,
        &rid(),
        json!({"executionId": corrupt, "expectedVersion": corrupt_version,
               "disposition": "confirmed_failure", "evidence": [{"kind": "supervisor"}]}),
    )
    .await;
    ev.record(
        "reconcile.corrupt-failure-refused",
        "http",
        json!({"status": status, "body": refused}),
    );
    assert_error(&refused, "evidence_insufficient");
    let (status, abandoned) = reconcile(
        &http,
        &rid(),
        json!({"executionId": corrupt, "expectedVersion": corrupt_version,
               "disposition": "abandoned", "evidence": [{"kind": "supervisor"}]}),
    )
    .await;
    ev.record(
        "reconcile.abandon-may-act",
        "http",
        json!({"status": status, "body": abandoned}),
    );
    assert_eq!(status, 200, "{abandoned}");
    assert_eq!(abandoned["data"]["outcome"], "abandoned_unknown");
    assert_eq!(abandoned["data"]["processMayAct"], true);
    assert_eq!(abandoned["data"]["taskState"], "unknown", "{abandoned}");
    let corrupt_after = row(&db, &corrupt).await;
    assert_ne!(
        corrupt_after["cleanup"], "confirmed_stopped",
        "{corrupt_after}"
    );
    let (status, still) = launch(&t9h, &rid(), long(once(&hold, &out, "t9-more"))).await;
    assert_eq!(status, 409, "{still}");
    assert_eq!(lines(&tick_file(&out, "t9-more", "once")), 0);
    until_growing(&corrupt_files).await;
    let (status, bad) = reconcile(
        &http,
        &rid(),
        json!({"executionId": reboot, "expectedVersion": 1, "disposition": "retry", "evidence": []}),
    )
    .await;
    assert_eq!(status, 400, "{bad}");
    assert_error(&bad, "invalid_arguments");

    // --- The bystander domain and the unrelated process ran throughout.
    until_growing(&bystander_files).await;
    assert!(alive(sentinel_pid), "the unrelated sentinel was touched");
    let sh = renewed(&http, &s, port).await;
    call(
        &sh,
        "execution.cancel",
        &rid(),
        json!({"executionId": bystander}),
    )
    .await;
    let bystander_done = settle(&sh, &bystander).await;
    assert_eq!(
        bystander_done["data"]["state"], "cancelled",
        "{bystander_done}"
    );
    quiet(&mut cessation, "bystander", &bystander_files).await;

    rescues.push(rescue(&format!("{} corrupt", out.display())));
    let _ = sentinel.kill();
    let _ = sentinel.wait();
    server.stop().await;
    let started_at = Instant::now();
    while !supervisor_pids(&home).is_empty() && started_at.elapsed() < Duration::from_secs(15) {
        tokio::time::sleep(Duration::from_millis(200)).await;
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

    // --- Evidence.
    let mut canaries = vec![SECRET, PROVIDER_KEY];
    let fresh_tokens: Vec<String> = sqlx::query_scalar(
        "SELECT token_digest FROM command_task_grants WHERE token_digest IS NOT NULL",
    )
    .fetch_all(&db)
    .await
    .unwrap();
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
    let reconciliations: String =
        sqlx::query("SELECT * FROM command_execution_reconciliations ORDER BY created_at")
            .fetch_all(&db)
            .await
            .unwrap()
            .iter()
            .map(|r| {
                let mut out = serde_json::Map::new();
                for column in [
                    "id",
                    "execution_id",
                    "request_id",
                    "resolver",
                    "disposition",
                    "outcome",
                    "expected_version",
                    "prior_state",
                    "resulting_state",
                    "evidence",
                    "cost",
                    "created_at",
                ] {
                    let value: Option<String> = r
                        .try_get::<Option<String>, _>(column)
                        .ok()
                        .flatten()
                        .or_else(|| r.try_get::<i64, _>(column).ok().map(|v| v.to_string()));
                    out.insert(column.into(), json!(value));
                }
                scrub(&Value::Object(out).to_string(), &canaries) + "\n"
            })
            .collect();
    let executions: String = sqlx::query_scalar::<_, String>(
        "SELECT json_object('executionId', id, 'taskId', task_id, 'state', state, 'version', version, \
         'stopReason', stop_reason, 'cleanup', cleanup, 'outcome', outcome, 'launch', json(launch), \
         'stopEvidence', json(stop_evidence)) FROM command_executions ORDER BY created_at",
    )
    .fetch_all(&db)
    .await
    .unwrap()
    .into_iter()
    .map(|r| r + "\n")
    .collect();
    let catalog = rushdino_common::commands::Catalog::compiled();
    let manifest = json!({
        "scenario": "H15 recover and reconcile interrupted executions without replaying effects (A15, A29)",
        "commit": head_commit(),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "osVersion": String::from_utf8_lossy(&std::process::Command::new("/usr/bin/sw_vers").arg("-productVersion").output().unwrap().stdout).trim(),
        "backend": {"name": "process_supervisor", "policy": "seatbelt_label", "helperSha256": helper_sha},
        "toolchain": {"clang": clang, "sdk": sdk, "readRoots": read_roots},
        "model": "recorded OpenAI-compatible stream: idle runs answer text, a HANG objective never answers; every command is a direct request",
        "fixture": {"holdCSha256": sha(HOLD_C.as_bytes()), "holdBinarySha256": hold_sha},
        "catalogHash": catalog.hash(),
        "catalogVersion": catalog.catalog_version,
        "bounds": {"serverLossMs": SERVER_LOSS_BOUND_MS, "monitorSlackMs": MONITOR_SLACK_MS, "stopBoundMs": STOP_BOUND.as_millis() as u64},
        "crashPoints": {
            "serverLoss": "server runtime dropped with domains running",
            "combinedLoss": "Supervisors SIGKILLed while the server is down",
            "midStop": "Supervisor SIGKILLed after its stopping record",
            "intentOnly": "intent row committed, no Supervisor prepare (planted while stopped)",
            "receiptLost": "spawned and journaled, launch receipt rolled back in the database",
            "preparedOnly": "journal truncated after prepare; process ran once and exited",
            "hostReboot": "SIMULATED: tree killed by the harness and the journal re-sealed with a foreign boot identity",
            "corruptJournal": "one journal byte flipped",
            "observationLost": "row set to the watcher's unreachable outcome",
            "queueEntry": "admitted run rolled back to queued",
        },
        "runtimeHome": "disposable tempdir ending in .rushdino, removed after the test",
        "harnessRescue": rescues,
        "notExercised": "a real host reboot and sleep/resume (#107); desktop presentation (#106); Workflow-owned executions (none exist yet)",
        "credentialDigestsAtEnd": fresh_tokens.len(),
        "events": events.len(),
    });
    let dir = support::write_evidence(
        "execution_recovery",
        &manifest,
        &events,
        "cargo build -p rushdino-supervisor && cargo test -p rushdino-cli --test it execution_recovery:: -- --nocapture\n",
        &[
            ("journal.jsonl", journals),
            ("cessation.jsonl", cessation.iter().map(|c| format!("{c}\n")).collect()),
            ("reconciliations.jsonl", reconciliations),
            ("executions.jsonl", scrub(&executions, &canaries)),
            ("checks.txt", CHECKS.join("\n") + "\n"),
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

/// The recovered row once startup settled it: running or terminal.
async fn settled_or_running(db: &SqlitePool, id: &str) -> Value {
    let started = Instant::now();
    loop {
        let row = row(db, id).await;
        if row["state"] != "queued" {
            return row;
        }
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "{id} stayed queued"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
