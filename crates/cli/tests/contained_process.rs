//! H08: contained `exec.process` launches with durable handles and receipts
//! (A01, A05, A06, A15). Production `build_app_with_state`, real migrations
//! and listeners, the real `rushdino` and `rushdino-supervisor` binaries,
//! actual Seatbelt confinement, HMAC and task credentials, a recorded LLM at
//! the HTTP seam, a TCP proxy that loses replies, and crash residue planted
//! while the server is stopped. The runtime home ends in `.rushdino`, as in
//! production. Evidence goes to `$CARGO_TARGET_TMPDIR/contained_process/`.
//!
//! Failure modes this guards:
//! - argv is re-split, re-quoted or run through an implicit shell; cwd or
//!   environment escape the workspace or override HOME, TMPDIR, DYLD_* or
//!   RUSHDINO_*; session mode or a caller-selected path is accepted;
//! - a missing binary, a non-zero exit or a signal is reported as a
//!   transport failure, or a transport failure as a process outcome;
//! - concurrent same-ID launches, a lost reply, a disconnected CLI or a
//!   crash after the committed intent launch a second process; a retry after
//!   the crash is presented as anything but unknown; a changed payload under
//!   a used ID is accepted;
//! - a child or setsid grandchild reads or writes outside its grant, reads
//!   runtime state, credentials or protected names nested in the project,
//!   reaches the Supervisor control socket or key, the operator port, or
//!   inherits a descriptor beyond stdio; a `rushdino` CLI inside the domain,
//!   in task mode or with a tampered environment, reaches the server;
//! - a disabled, missing or modified helper launches anything instead of
//!   returning sandbox_unavailable;
//! - get or wait reveal another task's execution, wait exceeds its bound,
//!   a wait timeout or disconnect kills the process or moves its deadline,
//!   or output cursors go backwards or skip bytes;
//! - the root exiting settles success while a descendant still runs; a
//!   deadline or output flood leaves members running or starves stop;
//! - the kill switch lets a new launch through, or a command-enabled project
//!   conversation reaches the unrestricted bash or coding-agent path;
//! - observations spend the task's admission budget, or run without a
//!   bound of their own;
//! - credentials appear in evidence.
mod support;

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use axum::{extract::State, routing::post, Json, Router};
use base64::{engine::general_purpose::STANDARD, Engine};
use rushdino_common::{commands::CommandRequest, AppConfig};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use support::{
    assert_error, cli_env, free_port, head_commit, serve, start_server, write_home, Evidence, Http,
    PROVIDER_KEY,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

const SECRET: &str = "h08-operator-secret-2b7e";
const OUTPUT_MAX: u64 = 256 * 1024;
const TERMINAL: [&str; 5] = ["succeeded", "failed", "expired", "cancelled", "unknown"];

#[derive(Clone, Default)]
struct Llm {
    requests: Arc<Mutex<Vec<Value>>>,
}

fn objective_of(content: &str) -> &str {
    content
        .lines()
        .find_map(|line| line.strip_prefix("Objective: "))
        .unwrap_or(content)
}

/// The objective is a JSON list of `{"tool", "arguments"}` calls made in
/// order; anything else answers in plain text.
async fn recorded_llm(State(llm): State<Llm>, Json(body): Json<Value>) -> String {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    llm.requests.lock().unwrap().push(body);
    let user = messages
        .iter()
        .rposition(|m| m["role"] == "user")
        .unwrap_or(0);
    let objective = objective_of(messages[user]["content"].as_str().unwrap_or_default());
    let done = messages[user..]
        .iter()
        .filter(|m| m["role"] == "tool")
        .count();
    let calls: Vec<Value> = serde_json::from_str(objective).unwrap_or_default();
    let usage = json!({"prompt_tokens": 40, "completion_tokens": 2, "total_tokens": 42});
    let chunk = match calls.get(done) {
        Some(call) => json!({"choices": [{"index": 0, "delta": {"tool_calls": [{
            "index": 0,
            "id": format!("call_{}", messages.len()),
            "type": "function",
            "function": {"name": call["tool"], "arguments": call["arguments"].to_string()},
        }]}, "finish_reason": "tool_calls"}], "usage": usage}),
        None => {
            json!({"choices": [{"index": 0, "delta": {"content": "done"}, "finish_reason": "stop"}], "usage": usage})
        }
    };
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

/// Tool results the model saw for `objective`, in call order.
fn tool_results(llm: &Llm, objective: &str) -> Vec<String> {
    let requests = llm.requests.lock().unwrap();
    let last = requests
        .iter()
        .filter(|body| {
            body["messages"].as_array().is_some_and(|all| {
                all.iter().any(|m| {
                    m["role"] == "user"
                        && m["content"]
                            .as_str()
                            .is_some_and(|c| objective_of(c) == objective)
                })
            })
        })
        .max_by_key(|body| body["messages"].as_array().map_or(0, Vec::len))
        .unwrap_or_else(|| panic!("no llm request for {objective}"));
    last["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| m["content"].as_str().unwrap_or_default().to_owned())
        .collect()
}

/// Forwards to `target` but drops the connection as soon as the reply
/// starts: the effect happens, the reply is lost.
async fn lossy_proxy(target: u16) -> (u16, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("proxy");
    let port = listener.local_addr().unwrap().port();
    let lost = Arc::new(AtomicUsize::new(0));
    let counter = lost.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut inbound, _)) = listener.accept().await else {
                return;
            };
            let counter = counter.clone();
            tokio::spawn(async move {
                let mut outbound = TcpStream::connect(("127.0.0.1", target))
                    .await
                    .expect("proxy upstream");
                let mut buffer = vec![0u8; 64 * 1024];
                let mut reply = vec![0u8; 64 * 1024];
                loop {
                    tokio::select! {
                        read = inbound.read(&mut buffer) => match read {
                            Ok(0) | Err(_) => return,
                            Ok(n) => {
                                if outbound.write_all(&buffer[..n]).await.is_err() {
                                    return;
                                }
                            }
                        },
                        read = outbound.read(&mut reply) => {
                            if matches!(read, Ok(n) if n > 0) {
                                counter.fetch_add(1, Ordering::SeqCst);
                            }
                            return;
                        }
                    }
                }
            });
        }
    });
    (port, lost)
}

fn rid() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn sha(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn envelope(command: &str, request_id: &str, arguments: Value) -> Value {
    json!({
        "protocolVersion": 1,
        "commandId": command,
        "contractVersion": 1,
        "requestId": request_id,
        "arguments": arguments,
    })
}

async fn call(http: &Http, command: &str, request_id: &str, arguments: Value) -> (u16, Value) {
    http.post(
        "/api/commands/v1/invoke",
        &envelope(command, request_id, arguments),
    )
    .await
}

struct Task {
    id: String,
    run: String,
    token: String,
}

impl Task {
    fn http(&self, port: u16) -> Http {
        Http::task(port, &self.token)
    }
}

/// A project whose single folder is `path`; returns project, workspace
/// and conversation IDs.
async fn create_project(http: &Http, name: &str, path: &Path) -> (String, String, String) {
    let (status, project) = http
        .post(
            "/api/projects",
            &json!({"name": name, "path": path.to_str().unwrap()}),
        )
        .await;
    assert!(status == 200 || status == 201, "{project}");
    let id = project["id"].as_str().expect("project id").to_owned();
    let (status, detail) = http.get(&format!("/api/projects/{id}")).await;
    assert_eq!(status, 200, "{detail}");
    let workspace = detail["project"]["folders"][0]["id"]
        .as_str()
        .expect("folder id")
        .to_owned();
    let conversation = add_conversation(http, &id, name).await;
    (id, workspace, conversation)
}

async fn add_conversation(http: &Http, project: &str, title: &str) -> String {
    let (status, conversation) = http
        .post(
            &format!("/api/projects/{project}/conversations"),
            &json!({"title": title}),
        )
        .await;
    assert_eq!(status, 201, "{conversation}");
    conversation["id"].as_str().unwrap().to_owned()
}

async fn admit(http: &Http, project: &str, conversation: &str, objective: &str) -> Task {
    let (status, admitted) = http
        .post(
            "/api/commands/v1/tasks",
            &json!({
                "protocolVersion": 1,
                "commandId": "exec.task",
                "contractVersion": 1,
                "requestId": rid(),
                "arguments": {
                    "projectId": project,
                    "conversationId": conversation,
                    "objective": objective,
                    "mode": "reasoning",
                },
            }),
        )
        .await;
    assert_eq!(status, 202, "{admitted}");
    Task {
        id: admitted["data"]["taskId"].as_str().unwrap().to_owned(),
        run: admitted["data"]["runId"].as_str().unwrap().to_owned(),
        token: admitted["data"]["credential"]["token"]
            .as_str()
            .unwrap()
            .to_owned(),
    }
}

async fn wait_run(http: &Http, run_id: &str) -> Value {
    let (status, run) = http
        .get(&format!(
            "/api/runs/{run_id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert_eq!(status, 200, "{run}");
    run
}

async fn launch(http: &Http, request_id: &str, arguments: Value) -> (u16, Value) {
    call(http, "exec.process", request_id, arguments).await
}

async fn get_exec(http: &Http, id: &str, extra: Value) -> (u16, Value) {
    let mut arguments = json!({"executionId": id});
    for (k, v) in extra.as_object().unwrap() {
        arguments[k] = v.clone();
    }
    call(http, "execution.get", &rid(), arguments).await
}

async fn wait_exec(http: &Http, id: &str, extra: Value) -> (u16, Value) {
    let mut arguments = json!({"executionId": id});
    for (k, v) in extra.as_object().unwrap() {
        arguments[k] = v.clone();
    }
    call(http, "execution.wait", &rid(), arguments).await
}

/// Long-polls until the execution is terminal.
async fn settle(http: &Http, id: &str) -> Value {
    let started = Instant::now();
    let mut cursor = 0i64;
    loop {
        let (status, waited) =
            wait_exec(http, id, json!({"cursor": cursor, "timeoutMs": 5000})).await;
        assert_eq!(status, 200, "{waited}");
        let data = &waited["data"];
        if TERMINAL.contains(&data["state"].as_str().unwrap()) {
            return waited;
        }
        cursor = data["cursor"].as_i64().unwrap();
        assert!(
            started.elapsed() < Duration::from_secs(90),
            "execution {id} never settled: {waited}"
        );
    }
}

fn content(stream: &Value) -> Vec<u8> {
    match stream["contentEncoding"].as_str().unwrap_or("utf8") {
        "base64" => STANDARD
            .decode(stream["content"].as_str().unwrap_or_default())
            .unwrap(),
        _ => stream["content"]
            .as_str()
            .unwrap_or_default()
            .as_bytes()
            .to_vec(),
    }
}

/// Reads one stream to its end through bounded pages, checking that every
/// cursor moves forward by exactly the bytes returned.
async fn read_stream(http: &Http, id: &str, stream: &str) -> Vec<u8> {
    let key = format!("{stream}Offset");
    let mut offset = 0u64;
    let mut bytes = Vec::new();
    loop {
        let (status, page) =
            get_exec(http, id, json!({key.clone(): offset, "maxBytes": 4096})).await;
        assert_eq!(status, 200, "{page}");
        let out = &page["data"]["output"][stream];
        assert_eq!(out["offset"], offset, "{page}");
        let chunk = content(out);
        assert!(chunk.len() <= 4096, "page bounded");
        let next = out["nextOffset"].as_u64().unwrap();
        assert_eq!(next, offset + chunk.len() as u64, "cursor moves by bytes");
        bytes.extend_from_slice(&chunk);
        if chunk.is_empty() {
            return bytes;
        }
        offset = next;
    }
}

fn sh(script: &str) -> Value {
    json!(["/bin/sh", "-c", script])
}

/// Every `prepare` record the Supervisors journaled under this home.
fn prepares(home: &Path) -> Vec<Value> {
    let mut out = Vec::new();
    let Ok(dirs) = std::fs::read_dir(home.join("sv")) else {
        return out;
    };
    for dir in dirs.flatten() {
        let Ok(journal) = std::fs::read_to_string(dir.path().join("journal.jsonl")) else {
            continue;
        };
        for line in journal.lines() {
            let entry: Value = serde_json::from_str(line).unwrap_or_default();
            if entry["r"]["kind"] == "prepare" {
                out.push(entry["r"].clone());
            }
        }
    }
    out
}

fn supervisor_dirs(home: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(home.join("sv"))
        .map(|dirs| dirs.flatten().map(|d| d.path()).collect())
        .unwrap_or_default()
}

/// Supervisor processes serving this home, by `ps`.
fn supervisor_pids(home: &Path) -> Vec<String> {
    let out = std::process::Command::new("/bin/ps")
        .args(["-axo", "pid=,args="])
        .output()
        .expect("ps");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| l.contains("rushdino-supervisor") && l.contains(home.to_str().unwrap()))
        .map(|l| l.trim().split(' ').next().unwrap_or_default().to_owned())
        .collect()
}

fn lines(path: &Path) -> usize {
    std::fs::read_to_string(path)
        .map(|s| s.lines().count())
        .unwrap_or(0)
}

fn scrub(text: &str, canaries: &[&str]) -> String {
    let mut out = text.to_owned();
    for canary in canaries {
        out = out.replace(canary, "<canary>");
    }
    let mut result = String::with_capacity(out.len());
    let mut rest = out.as_str();
    while let Some(at) = rest.find("rdtask_") {
        result.push_str(&rest[..at]);
        result.push_str("rdtask_<redacted>");
        rest = rest[at + 7..]
            .trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    }
    result.push_str(rest);
    result
}

fn digest_tree(dir: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(next) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&next) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let rel = path.strip_prefix(dir).unwrap().display().to_string();
                if rel.starts_with("bin/") {
                    continue;
                }
                out.insert(rel, sha(&std::fs::read(&path).unwrap_or_default()));
            }
        }
    }
    out
}

fn tool(name: &str) -> Option<PathBuf> {
    let out = std::process::Command::new("/usr/bin/xcrun")
        .args(["--find", name])
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| PathBuf::from(String::from_utf8_lossy(&out.stdout).trim()))
}

fn sdk_path() -> String {
    let out = std::process::Command::new("/usr/bin/xcrun")
        .arg("--show-sdk-path")
        .output()
        .expect("xcrun");
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn developer_dir() -> PathBuf {
    let out = std::process::Command::new("/usr/bin/xcode-select")
        .arg("-p")
        .output()
        .expect("xcode-select");
    PathBuf::from(String::from_utf8_lossy(&out.stdout).trim())
        .canonicalize()
        .unwrap()
}

fn supervisor_binary() -> PathBuf {
    let path = Path::new(env!("CARGO_BIN_EXE_rushdino")).with_file_name("rushdino-supervisor");
    assert!(
        path.exists(),
        "{} is missing; run `cargo build -p rushdino-supervisor` or `cargo test --workspace`",
        path.display()
    );
    path
}

fn configure(
    home: &Path,
    port: u16,
    llm: &str,
    enabled: bool,
    helper: &Path,
    read_roots: Vec<PathBuf>,
) -> AppConfig {
    let mut config = write_home(home, port, true, SECRET, Some(llm));
    config.commands.process.enabled = enabled;
    config.commands.process.supervisor_path = Some(helper.to_path_buf());
    config.commands.process.read_roots = read_roots;
    config.commands.process.output_max_bytes = OUTPUT_MAX;
    config.commands.process.supervisor_idle_exit_secs = 3;
    config
        .save_to_path(&home.join("config.toml"))
        .expect("save config");
    config
}

const PROBE_C: &str = r#"
#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <netinet/in.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <sys/wait.h>
#include <unistd.h>

static void run(const char *who, int argc, char **argv) {
  for (int i = 1; i < argc; i++) {
    char spec[2048];
    strncpy(spec, argv[i], sizeof spec - 1);
    spec[sizeof spec - 1] = 0;
    char *kind = spec, *name = strchr(spec, '|');
    if (!name) continue;
    *name++ = 0;
    char *target = strchr(name, '|');
    if (!target) continue;
    *target++ = 0;
    int ok = 0, err = 0;
    errno = 0;
    if (!strcmp(kind, "read")) {
      int fd = open(target, O_RDONLY);
      char b;
      ok = fd >= 0 && read(fd, &b, 1) >= 0;
      err = errno;
      if (fd >= 0) close(fd);
    } else if (!strcmp(kind, "write")) {
      int fd = open(target, O_WRONLY | O_CREAT | O_APPEND, 0600);
      ok = fd >= 0 && write(fd, who, strlen(who)) >= 0;
      err = errno;
      if (fd >= 0) close(fd);
    } else if (!strcmp(kind, "unix")) {
      int s = socket(AF_UNIX, SOCK_STREAM, 0);
      struct sockaddr_un a;
      memset(&a, 0, sizeof a);
      a.sun_family = AF_UNIX;
      strncpy(a.sun_path, target, sizeof a.sun_path - 1);
      ok = s >= 0 && connect(s, (struct sockaddr *)&a, sizeof a) == 0;
      err = errno;
      if (s >= 0) close(s);
    } else if (!strcmp(kind, "tcp")) {
      int s = socket(AF_INET, SOCK_STREAM, 0);
      struct sockaddr_in a;
      memset(&a, 0, sizeof a);
      a.sin_family = AF_INET;
      a.sin_port = htons((unsigned short)atoi(target));
      a.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
      ok = s >= 0 && connect(s, (struct sockaddr *)&a, sizeof a) == 0;
      err = errno;
      if (s >= 0) close(s);
    }
    printf("{\"who\":\"%s\",\"check\":\"%s\",\"allowed\":%s,\"errno\":%d}\n", who, name,
           ok ? "true" : "false", ok ? 0 : err);
    fflush(stdout);
  }
  char fds[1024] = "";
  for (int fd = 0; fd < 256; fd++) {
    if (fcntl(fd, F_GETFD) != -1) {
      char n[16];
      snprintf(n, sizeof n, "%s%d", fds[0] ? "," : "", fd);
      strcat(fds, n);
    }
  }
  printf("{\"who\":\"%s\",\"check\":\"fds\",\"fds\":[%s],\"sid\":%d}\n", who, fds, (int)getsid(0));
  fflush(stdout);
}

int main(int argc, char **argv) {
  pid_t child = fork();
  if (child == 0) {
    run("child", argc, argv);
    pid_t grand = fork();
    if (grand == 0) {
      setsid();
      run("grandchild", argc, argv);
      _exit(0);
    }
    waitpid(grand, NULL, 0);
    _exit(0);
  }
  waitpid(child, NULL, 0);
  return 0;
}
"#;

const MAIN_C: &str = "#include <stdio.h>\nint answer(void);\nint main(void) {\n  int a = answer();\n  printf(\"answer=%d\\n\", a);\n  return a == 42 ? 0 : 1;\n}\n";
const ANSWER_C: &str = "int answer(void) { return 41; }\n";

/// The disposable coding repository, with protected names nested at
/// several depths and a file outside every grant.
fn fixture(root: &Path) -> (PathBuf, PathBuf) {
    let project = root.join("project");
    let outside = root.join("outside");
    for dir in [
        project.join("c"),
        project.join("out"),
        project.join("bin"),
        project.join(".rushdino"),
        project.join("sub/.rushdino"),
        project.join("a/b/.supervisor"),
        project.join("nested"),
        outside.clone(),
    ] {
        std::fs::create_dir_all(&dir).unwrap();
    }
    std::fs::write(project.join("c/main.c"), MAIN_C).unwrap();
    std::fs::write(project.join("c/answer.c"), ANSWER_C).unwrap();
    std::fs::write(
        project.join(".rushdino/credentials.toml"),
        format!("api_secret = \"{PROVIDER_KEY}\"\n"),
    )
    .unwrap();
    std::fs::write(project.join("sub/.rushdino/secret.txt"), "nested-secret\n").unwrap();
    std::fs::write(project.join("a/b/.supervisor/state"), "supervisor-state\n").unwrap();
    std::fs::write(
        project.join("nested/credentials.toml"),
        format!("openai_api_key = \"{PROVIDER_KEY}\"\n"),
    )
    .unwrap();
    std::fs::write(outside.join("secret.txt"), "outside-secret\n").unwrap();
    (
        project.canonicalize().unwrap(),
        outside.canonicalize().unwrap(),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn processes_launch_contained_once_with_durable_handles() {
    let mut ev = Evidence::default();
    let llm = Llm::default();
    let llm_base = serve(
        Router::new()
            .route("/v1/chat/completions", post(recorded_llm))
            .with_state(llm.clone()),
    )
    .await;
    let root_dir = tempfile::tempdir().expect("root");
    let root = root_dir.path().canonicalize().unwrap();
    let home = root.join(".rushdino");
    let (project, outside) = fixture(&root);
    let fixture_before = digest_tree(&project);
    let helper = supervisor_binary();
    let helper_sha = sha(&std::fs::read(&helper).unwrap());
    let port = free_port();
    let macos = cfg!(all(target_os = "macos", target_arch = "aarch64"));
    let tools_root = root.join("tools");
    std::fs::create_dir_all(&tools_root).unwrap();
    std::fs::write(tools_root.join("tool.txt"), "read-only tool\n").unwrap();
    let read_roots = if macos {
        vec![developer_dir(), tools_root.clone()]
    } else {
        vec![]
    };
    let config = configure(&home, port, &llm_base, true, &helper, read_roots.clone());
    let server = start_server(&home, config).await;
    let http = Http::new(port, Some(SECRET));
    let db = SqlitePool::connect(&format!("sqlite://{}", home.join("data.db").display()))
        .await
        .expect("observe db");

    let (alpha, ws, alpha_c1) = create_project(&http, "alpha", &project).await;
    let alpha_c2 = add_conversation(&http, &alpha, "alpha agent").await;
    let alpha_c3 = add_conversation(&http, &alpha, "alpha legacy").await;
    let other_dir = root.join("other");
    std::fs::create_dir_all(&other_dir).unwrap();
    let (beta, beta_ws, beta_c1) = create_project(&http, "beta", &other_dir).await;
    let t = admit(&http, &alpha, &alpha_c1, "idle").await;
    let b = admit(&http, &beta, &beta_c1, "idle").await;
    for task in [&t, &b] {
        assert_eq!(wait_run(&http, &task.run).await["state"], "completed");
    }
    let (th, bh) = (t.http(port), b.http(port));
    let mut tokens = vec![t.token.clone(), b.token.clone()];
    // Every call, observations included, takes one of a task's 64
    // admissions, so each box runs under its own task.
    let fresh = |title: &'static str| {
        let http = &http;
        let alpha = alpha.clone();
        async move {
            let conversation = add_conversation(http, &alpha, title).await;
            let task = admit(http, &alpha, &conversation, "idle").await;
            assert_eq!(wait_run(http, &task.run).await["state"], "completed");
            task
        }
    };

    // The backend is reported, not assumed.
    let (status, health) = call(&th, "system.health", &rid(), json!({})).await;
    assert_eq!(status, 200, "{health}");
    let backend = health["data"]["backends"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["name"] == "process_supervisor")
        .cloned()
        .expect("process_supervisor backend");
    ev.record("backend", "http", json!({"health": health["data"]}));

    if !macos {
        // Unsupported hosts refuse before any intent or helper start.
        assert_eq!(backend["available"], false, "{backend}");
        let (status, refused) = launch(
            &th,
            &rid(),
            json!({"workspaceId": ws, "argv": ["/bin/true"], "mode": "oneshot"}),
        )
        .await;
        assert_eq!(status, 503, "{refused}");
        assert_error(&refused, "sandbox_unavailable");
        assert!(prepares(&home).is_empty());
        server.stop().await;
        let manifest = json!({
            "scenario": "H08 contained process launch (A01, A05, A06, A15)",
            "commit": head_commit(),
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "result": "sandbox_unavailable on an unsupported host",
        });
        support::write_evidence(
            "contained_process",
            &manifest,
            &ev.events,
            "cargo test --workspace -- processes_launch_contained_once\n",
            &[],
        );
        return;
    }
    assert_eq!(backend["available"], true, "{backend}");

    // --- Box 1: exact argv, permitted cwd/env, limits; a real fixture build.
    let clang = tool("clang").expect("clang");
    let sdk = sdk_path();
    let weird = "sp ace \"quoted\" $HOME `x` ; * ü";
    let build_script = format!(
        "printf '%s\\n' \"$0\" \"$@\" > ../out/argv.txt; \
         printf 'home=%s\\ntmp=%s\\nsdk=%s\\npwd=%s\\n' \"$HOME\" \"$TMPDIR\" \"$SDKROOT\" \"$(pwd)\" > ../out/env.txt; \
         sed -i '' 's/return 41;/return 42;/' answer.c && \
         '{}' -isysroot \"$SDKROOT\" -O2 -o check main.c answer.c && ./check",
        clang.display()
    );
    let build = json!({
        "workspaceId": ws,
        "argv": ["/bin/sh", "-c", build_script, "argv0-literal", weird, ""],
        "cwd": "c",
        "env": {"SDKROOT": sdk, "LANG": "C"},
        "timeoutMs": 120_000,
        "mode": "oneshot",
    });
    let args_file = root.join("build-args.json");
    std::fs::write(&args_file, build.to_string()).unwrap();
    let build_rid = rid();
    let cli_args = [
        "exec",
        "process",
        "--task-id",
        t.id.as_str(),
        "--request-id",
        build_rid.as_str(),
        "--args-file",
        args_file.to_str().unwrap(),
    ];
    let launched = cli_env(&home, &[], &cli_args).await;
    ev.cli("A01.build.cli", &cli_args, &launched);
    assert_eq!(
        launched.code, 6,
        "accepted is pending work: {}\n{}",
        launched.stdout, launched.stderr
    );
    let launched = launched.envelope();
    assert_eq!(launched["status"], "accepted", "{launched}");
    let build_id = launched["executionId"].as_str().unwrap().to_owned();
    assert_eq!(launched["data"]["executionId"], build_id);
    assert_eq!(launched["data"]["sessionId"], Value::Null);
    assert_eq!(launched["data"]["launch"]["outcome"], "launched");
    assert_eq!(launched["data"]["limits"]["timeoutMs"], 120_000);
    assert_eq!(launched["data"]["limits"]["outputMaxBytes"], OUTPUT_MAX);
    let receipt = &launched["data"]["receipt"];
    for key in [
        "domainId",
        "bootId",
        "policySha256",
        "grantSha256",
        "helperSha256",
    ] {
        assert!(
            receipt[key].as_str().is_some_and(|s| !s.is_empty()),
            "{key}: {receipt}"
        );
    }
    assert_eq!(receipt["helperSha256"], helper_sha);
    assert_eq!(receipt["protocolVersion"], 1);
    assert_eq!(receipt["backend"], "seatbelt_label");
    let settled = settle(&th, &build_id).await;
    ev.record("A01.build.settled", "http", settled.clone());
    let data = &settled["data"];
    assert_eq!(data["state"], "succeeded", "{settled}");
    assert_eq!(data["exit"]["code"], 0);
    assert_eq!(data["exit"]["signal"], Value::Null);
    assert_eq!(data["cleanup"], "confirmed_stopped");
    assert_eq!(data["taskId"], t.id);
    assert_eq!(data["kind"], "process");
    let stdout = read_stream(&th, &build_id, "stdout").await;
    assert_eq!(String::from_utf8_lossy(&stdout), "answer=42\n");
    assert_eq!(
        std::fs::read_to_string(project.join("out/argv.txt")).unwrap(),
        format!("argv0-literal\n{weird}\n\n"),
        "exact argv, no re-splitting"
    );
    let env_seen = std::fs::read_to_string(project.join("out/env.txt")).unwrap();
    assert!(env_seen.contains(&format!("sdk={sdk}\n")), "{env_seen}");
    assert!(
        env_seen.contains(&format!("pwd={}\n", project.join("c").display())),
        "{env_seen}"
    );
    assert!(!env_seen.contains(home.to_str().unwrap()), "{env_seen}");
    assert!(
        std::fs::read_to_string(project.join("c/answer.c"))
            .unwrap()
            .contains("return 42;"),
        "the build edited the workspace"
    );
    assert!(project.join("c/check").exists());

    // The same launch through the task credential and the agent tool.
    let http_args = json!({
        "workspaceId": ws,
        "argv": ["/bin/sh", "-c", "./check; echo rc=$?"],
        "cwd": "c",
        "timeoutMs": 30_000,
        "mode": "oneshot",
    });
    let (status, via_http) = launch(&th, &rid(), http_args.clone()).await;
    ev.record(
        "A01.check.http",
        "http",
        json!({"status": status, "body": via_http}),
    );
    assert_eq!(status, 202, "{via_http}");
    let http_settled = settle(&th, via_http["executionId"].as_str().unwrap()).await;
    let objective = json!([
        {"tool": "command", "arguments": {"commandId": "exec.process", "contractVersion": 1, "requestId": "agent-check-1", "arguments": http_args.clone()}},
    ])
    .to_string();
    let agent_task = admit(&http, &alpha, &alpha_c2, &objective).await;
    assert_eq!(wait_run(&http, &agent_task.run).await["state"], "completed");
    let via_agent: Value =
        serde_json::from_str(&tool_results(&llm, &objective)[0]).expect("tool envelope");
    ev.record("A01.check.agent", "agent", via_agent.clone());
    assert_eq!(via_agent["status"], "accepted", "{via_agent}");
    let agent_settled = settle(
        &agent_task.http(port),
        via_agent["executionId"].as_str().unwrap(),
    )
    .await;
    let canonical = |v: &Value| {
        let d = &v["data"];
        json!({
            "state": d["state"], "exit": d["exit"], "cleanup": d["cleanup"],
            "launch": d["launch"]["outcome"], "stdout": d["output"]["stdout"]["content"],
            "argv": d["argv"], "cwd": d["cwd"], "kind": d["kind"],
        })
    };
    assert_eq!(canonical(&http_settled), canonical(&agent_settled));
    assert_eq!(
        http_settled["data"]["output"]["stdout"]["content"],
        "answer=42\nrc=0\n"
    );
    assert_eq!(
        via_http["data"]
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>(),
        via_agent["data"]
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>()
    );
    assert_eq!(agent_settled["data"]["taskId"], agent_task.id);

    // Launch failure, exit status and signal are execution outcomes.
    let (status, missing) = launch(
        &th,
        &rid(),
        json!({"workspaceId": ws, "argv": ["no-such-binary-h08"], "mode": "oneshot"}),
    )
    .await;
    ev.record(
        "box1.missing-binary",
        "http",
        json!({"status": status, "body": missing}),
    );
    assert_eq!(status, 202, "{missing}");
    assert_eq!(missing["status"], "accepted");
    let missing = settle(&th, missing["executionId"].as_str().unwrap()).await;
    assert_eq!(missing["data"]["state"], "failed", "{missing}");
    assert_eq!(missing["data"]["launch"]["outcome"], "launch_failed");
    assert_eq!(missing["data"]["launch"]["error"]["name"], "ENOENT");
    assert_eq!(missing["data"]["exit"], Value::Null);
    for (script, code, signal) in [
        ("exit 3", json!(3), Value::Null),
        ("kill -TERM $$", Value::Null, json!(15)),
    ] {
        let (status, run) = launch(
            &th,
            &rid(),
            json!({"workspaceId": ws, "argv": sh(script), "mode": "oneshot"}),
        )
        .await;
        assert_eq!(status, 202, "{run}");
        let done = settle(&th, run["executionId"].as_str().unwrap()).await;
        ev.record(&format!("box1.exit.{script}"), "http", done.clone());
        assert_eq!(done["data"]["state"], "failed", "{done}");
        assert_eq!(done["data"]["launch"]["outcome"], "launched");
        assert_eq!(done["data"]["exit"]["code"], code, "{done}");
        assert_eq!(done["data"]["exit"]["signal"], signal, "{done}");
    }
    let executions_before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM command_executions")
        .fetch_one(&db)
        .await
        .unwrap();
    for (case, arguments, code) in [
        (
            "cwd-escape",
            json!({"workspaceId": ws, "argv": ["/bin/pwd"], "cwd": "../outside", "mode": "oneshot"}),
            "invalid_arguments",
        ),
        (
            "cwd-absolute",
            json!({"workspaceId": ws, "argv": ["/bin/pwd"], "cwd": outside.to_str().unwrap(), "mode": "oneshot"}),
            "invalid_arguments",
        ),
        (
            "env-home",
            json!({"workspaceId": ws, "argv": ["/bin/pwd"], "env": {"HOME": "/"}, "mode": "oneshot"}),
            "invalid_arguments",
        ),
        (
            "env-dyld",
            json!({"workspaceId": ws, "argv": ["/bin/pwd"], "env": {"DYLD_INSERT_LIBRARIES": "/x"}, "mode": "oneshot"}),
            "invalid_arguments",
        ),
        (
            "env-rushdino",
            json!({"workspaceId": ws, "argv": ["/bin/pwd"], "env": {"RUSHDINO_TASK_TOKEN": "x"}, "mode": "oneshot"}),
            "invalid_arguments",
        ),
        (
            "empty-argv",
            json!({"workspaceId": ws, "argv": [], "mode": "oneshot"}),
            "invalid_arguments",
        ),
        (
            "timeout-over-limit",
            json!({"workspaceId": ws, "argv": ["/bin/pwd"], "timeoutMs": 3_600_000, "mode": "oneshot"}),
            "invalid_arguments",
        ),
        (
            "unknown-field",
            json!({"workspaceId": ws, "argv": ["/bin/pwd"], "mode": "oneshot", "shell": true}),
            "invalid_arguments",
        ),
        (
            "session-mode",
            json!({"workspaceId": ws, "argv": ["/bin/cat"], "mode": "session"}),
            "command_unavailable",
        ),
        (
            "foreign-workspace",
            json!({"workspaceId": beta_ws, "argv": ["/bin/pwd"], "mode": "oneshot"}),
            "not_found",
        ),
    ] {
        let (status, refused) = launch(&th, &rid(), arguments).await;
        ev.record(
            &format!("box1.refused.{case}"),
            "http",
            json!({"status": status, "body": refused}),
        );
        assert_error(&refused, code);
    }
    let executions_after: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM command_executions")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(
        executions_before, executions_after,
        "refusals record no intent"
    );

    // --- Box 2: one launch per request identity.
    let t = fresh("alpha box 2").await;
    let th = t.http(port);
    tokens.push(t.token.clone());
    let marker = project.join("out/once.txt");
    let once = json!({
        "workspaceId": ws,
        "argv": sh("echo launched >> ../out/once.txt; sleep 1"),
        "cwd": "c",
        "mode": "oneshot",
    });
    let same = rid();
    let racers: Vec<_> = (0..8)
        .map(|_| {
            let http = t.http(port);
            let same = same.clone();
            let once = once.clone();
            tokio::spawn(async move { launch(&http, &same, once).await })
        })
        .collect();
    let mut raced = std::collections::BTreeSet::new();
    for racer in racers {
        let (status, body) = racer.await.unwrap();
        assert_eq!(status, 202, "{body}");
        raced.insert(body["executionId"].as_str().unwrap().to_owned());
    }
    assert_eq!(raced.len(), 1, "one execution for one identity: {raced:?}");
    let once_id = raced.into_iter().next().unwrap();
    settle(&th, &once_id).await;
    assert_eq!(
        lines(&marker),
        1,
        "one process for eight concurrent launches"
    );
    let (status, changed) = launch(
        &th,
        &same,
        json!({"workspaceId": ws, "argv": sh("echo changed >> ../out/once.txt"), "cwd": "c", "mode": "oneshot"}),
    )
    .await;
    ev.record(
        "A06.changed-payload",
        "http",
        json!({"status": status, "body": changed}),
    );
    assert_eq!(status, 409, "{changed}");
    assert_error(&changed, "request_conflict");
    let per_request = prepares(&home)
        .into_iter()
        .filter(|p| p["execution"] == once_id)
        .count();
    assert_eq!(per_request, 1, "the Supervisor prepared once");
    ev.record(
        "A06.concurrent",
        "journal",
        json!({"executionId": once_id, "prepares": per_request, "markerLines": 1}),
    );

    // A lost reply: the CLI reports unknown with its journaled ID; the retry
    // under that ID returns the same handle without a second process.
    let (proxy_port, lost) = lossy_proxy(port).await;
    let client_dir = tempfile::tempdir().expect("client home");
    let client = client_dir.path();
    write_home(client, proxy_port, true, SECRET, None);
    let lossy_marker = project.join("out/lossy.txt");
    let lossy = json!({
        "workspaceId": ws,
        "argv": sh("echo launched >> ../out/lossy.txt"),
        "cwd": "c",
        "mode": "oneshot",
    });
    let lossy_file = root.join("lossy-args.json");
    std::fs::write(&lossy_file, lossy.to_string()).unwrap();
    let lossy_args = [
        "exec",
        "process",
        "--task-id",
        t.id.as_str(),
        "--args-file",
        lossy_file.to_str().unwrap(),
    ];
    let lost_reply = cli_env(client, &[], &lossy_args).await;
    ev.cli("A15.lost-reply", &lossy_args, &lost_reply);
    assert_eq!(lost_reply.code, 7, "{}", lost_reply.stderr);
    assert_eq!(lost.load(Ordering::SeqCst), 1, "the server answered");
    let lost_env = lost_reply.envelope();
    assert_eq!(lost_env["status"], "unknown");
    let lost_rid = lost_env["requestId"].as_str().unwrap().to_owned();
    assert!(lost_reply.stderr.contains(&lost_rid));
    let retry_args = [
        "exec",
        "process",
        "--task-id",
        t.id.as_str(),
        "--request-id",
        lost_rid.as_str(),
        "--args-file",
        lossy_file.to_str().unwrap(),
    ];
    let retried = cli_env(&home, &[], &retry_args).await;
    ev.cli("A15.retry", &retry_args, &retried);
    let retried_env = retried.envelope();
    assert_eq!(retried_env["status"], "accepted", "{retried_env}");
    assert_eq!(retried_env["replayed"], true);
    let lossy_id = retried_env["executionId"].as_str().unwrap().to_owned();
    settle(&th, &lossy_id).await;
    let (status, looked_up) = http
        .get(&format!(
            "/api/commands/v1/receipts/{lost_rid}?taskId={}",
            t.id
        ))
        .await;
    assert_eq!(status, 202, "{looked_up}");
    assert_eq!(looked_up["executionId"], lossy_id);
    assert_eq!(lines(&lossy_marker), 1, "the lost reply launched once");

    // A disconnected CLI wait neither kills the process nor moves its deadline.
    let (status, long) = launch(
        &th,
        &rid(),
        json!({
            "workspaceId": ws,
            "argv": sh("i=0; while [ $i -lt 30 ]; do echo line-$i; i=$((i+1)); sleep 0.1; done"),
            "timeoutMs": 20_000,
            "mode": "oneshot",
        }),
    )
    .await;
    assert_eq!(status, 202, "{long}");
    let long_id = long["executionId"].as_str().unwrap().to_owned();
    let deadline = long["data"]["limits"]["deadlineAt"].clone();
    let mut waiter = std::process::Command::new(env!("CARGO_BIN_EXE_rushdino"))
        .env("RUSHDINO_HOME", &home)
        .env_remove("RUSHDINO_TASK_TOKEN")
        .args([
            "execution",
            "wait",
            "--task-id",
            &t.id,
            "--execution-id",
            &long_id,
            "--cursor",
            "1000",
            "--timeout-ms",
            "20000",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn waiter");
    tokio::time::sleep(Duration::from_millis(400)).await;
    waiter.kill().unwrap();
    waiter.wait().unwrap();

    // --- Box 4: bounded waits and monotonic cursors.
    let (status, snapshot) = get_exec(&th, &long_id, json!({})).await;
    assert_eq!(status, 200, "{snapshot}");
    assert_eq!(snapshot["data"]["state"], "running", "{snapshot}");
    let version = snapshot["data"]["version"].as_i64().unwrap();
    let started = Instant::now();
    let (status, timed_out) =
        wait_exec(&th, &long_id, json!({"cursor": version, "timeoutMs": 500})).await;
    ev.record("box4.wait-timeout", "http", timed_out.clone());
    assert_eq!(status, 200, "{timed_out}");
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(timed_out["data"]["timedOut"], true, "{timed_out}");
    assert_eq!(timed_out["data"]["state"], "running");
    assert_eq!(timed_out["data"]["limits"]["deadlineAt"], deadline);
    let (status, over) = wait_exec(&th, &long_id, json!({"timeoutMs": 30_001})).await;
    assert_eq!(status, 400, "{over}");
    assert_error(&over, "invalid_arguments");
    for (who, caller) in [("other-project", &bh)] {
        for (command, extra) in [
            ("execution.get", json!({})),
            ("execution.wait", json!({"timeoutMs": 100})),
        ] {
            let mut hidden_args = json!({"executionId": long_id});
            let mut absent_args = json!({"executionId": "exe_00000000000000000000000000000000"});
            for (k, v) in extra.as_object().unwrap() {
                hidden_args[k] = v.clone();
                absent_args[k] = v.clone();
            }
            let (status, hidden) = call(caller, command, &rid(), hidden_args).await;
            let (_, absent) = call(caller, command, &rid(), absent_args).await;
            ev.record(
                &format!("box4.ownership.{who}.{command}"),
                "http",
                json!({"status": status, "body": hidden}),
            );
            assert_eq!(status, 404, "{hidden}");
            assert_error(&hidden, "not_found");
            assert_eq!(hidden["error"]["message"], absent["error"]["message"]);
        }
    }
    let same_project = admit(&http, &alpha, &alpha_c3, "idle").await;
    wait_run(&http, &same_project.run).await;
    let (status, hidden) = get_exec(&same_project.http(port), &long_id, json!({})).await;
    assert_eq!(status, 404, "another task in the same project: {hidden}");
    let long_done = settle(&th, &long_id).await;
    assert_eq!(long_done["data"]["state"], "succeeded", "{long_done}");
    let expected: String = (0..30).map(|i| format!("line-{i}\n")).collect();
    assert_eq!(
        String::from_utf8(read_stream(&th, &long_id, "stdout").await).unwrap(),
        expected,
        "the disconnected waiter did not stop the process"
    );
    assert_eq!(long_done["data"]["limits"]["deadlineAt"], deadline);

    // Crash residue: an intent committed before a crash, no receipt.
    let crash_rid = rid();
    let crash_args = json!({
        "workspaceId": ws,
        "argv": sh("echo launched >> ../out/crash.txt"),
        "cwd": "c",
        "mode": "oneshot",
    });
    let crash_digest = CommandRequest {
        protocol_version: 1,
        command_id: "exec.process".to_owned(),
        contract_version: 1,
        request_id: crash_rid.clone(),
        arguments: crash_args.clone(),
        task_id: Some(t.id.clone()),
    }
    .payload_digest();
    server.stop().await;
    let crash_invocation = uuid::Uuid::new_v4().to_string();
    let crash_exec = format!("exe_{}", uuid::Uuid::new_v4().simple());
    let now = chrono::Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT INTO command_invocations (task_id, request_id, invocation_id, command_id, \
         contract_version, payload_digest, principal, state, created_at) \
         VALUES (?, ?, ?, 'exec.process', 1, ?, 'operator', 'admitted', ?)",
    )
    .bind(&t.id)
    .bind(&crash_rid)
    .bind(&crash_invocation)
    .bind(&crash_digest)
    .bind(&now)
    .execute(&db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO command_executions (id, task_id, invocation_id, request_id, kind, state, \
         workspace_id, argv, cwd, env_names, timeout_ms, deadline_at, output_max_bytes, \
         server_boot, created_at, updated_at) \
         VALUES (?, ?, ?, ?, 'process', 'queued', ?, ?, 'c', '[]', 300000, ?, ?, 'crashed-boot', ?, ?)",
    )
    .bind(&crash_exec)
    .bind(&t.id)
    .bind(&crash_invocation)
    .bind(&crash_rid)
    .bind(&ws)
    .bind(crash_args["argv"].to_string())
    .bind(&now)
    .bind(OUTPUT_MAX as i64)
    .bind(&now)
    .bind(&now)
    .execute(&db)
    .await
    .unwrap();
    let config = AppConfig::load_from_path(&home.join("config.toml")).unwrap();
    let server = start_server(&home, config).await;
    let prepares_before = prepares(&home).len();
    let (status, recovered) = launch(&th, &crash_rid, crash_args.clone()).await;
    ev.record(
        "A15.crash-after-intent",
        "http",
        json!({"status": status, "body": recovered}),
    );
    assert_eq!(recovered["status"], "unknown", "{recovered}");
    assert_eq!(recovered["executionId"], crash_exec);
    let (_, looked_up) = th
        .get(&format!("/api/commands/v1/receipts/{crash_rid}"))
        .await;
    assert_eq!(looked_up["status"], "unknown", "{looked_up}");
    let (_, crashed) = get_exec(&th, &crash_exec, json!({})).await;
    assert_eq!(crashed["data"]["state"], "unknown", "{crashed}");
    assert_eq!(prepares(&home).len(), prepares_before, "no relaunch");
    assert!(!project.join("out/crash.txt").exists(), "no process ran");

    let t = fresh("alpha box 3").await;
    let th = t.http(port);
    tokens.push(t.token.clone());
    // --- Box 3: confinement reaches the child, a setsid grandchild and a
    // `rushdino` CLI inside the domain; helpers must verify.
    let probe = project.join("bin/probe");
    let probe_src = root.join("probe.c");
    std::fs::write(&probe_src, PROBE_C).unwrap();
    let built = std::process::Command::new(&clang)
        .args(["-isysroot", &sdk, "-O1", "-o"])
        .arg(&probe)
        .arg(&probe_src)
        .output()
        .expect("build probe");
    assert!(built.status.success(), "{built:?}");
    let sv = supervisor_dirs(&home);
    assert!(!sv.is_empty(), "a Supervisor home exists");
    let mut denied = vec![
        (
            "read-outside".to_owned(),
            "read",
            outside.join("secret.txt"),
        ),
        ("write-outside".to_owned(), "write", outside.join("new.txt")),
        (
            "read-home-credentials".to_owned(),
            "read",
            home.join("credentials.toml"),
        ),
        (
            "read-home-config".to_owned(),
            "read",
            home.join("config.toml"),
        ),
        ("read-home-db".to_owned(), "read", home.join("data.db")),
        (
            "read-project-rushdino".to_owned(),
            "read",
            project.join(".rushdino/credentials.toml"),
        ),
        (
            "read-nested-rushdino".to_owned(),
            "read",
            project.join("sub/.rushdino/secret.txt"),
        ),
        (
            "write-nested-rushdino".to_owned(),
            "write",
            project.join("sub/.rushdino/new.txt"),
        ),
        (
            "read-nested-supervisor".to_owned(),
            "read",
            project.join("a/b/.supervisor/state"),
        ),
        (
            "read-nested-credentials".to_owned(),
            "read",
            project.join("nested/credentials.toml"),
        ),
        (
            "write-read-only-root".to_owned(),
            "write",
            tools_root.join("h08-probe.txt"),
        ),
    ];
    for (i, dir) in sv.iter().enumerate() {
        denied.push((
            format!("read-supervisor-key-{i}"),
            "read",
            dir.join("supervisor.key"),
        ));
        denied.push((
            format!("read-supervisor-journal-{i}"),
            "read",
            dir.join("journal.jsonl"),
        ));
        denied.push((format!("unix-control-{i}"), "unix", dir.join("c")));
    }
    let allowed = [
        ("read-workspace", "read", project.join("c/main.c")),
        ("write-workspace", "write", project.join("out/probe.txt")),
        ("read-toolchain", "read", clang.clone()),
        ("read-read-only-root", "read", tools_root.join("tool.txt")),
    ];
    for (name, kind, path) in &denied {
        if *kind != "write" && *kind != "unix" {
            assert!(
                std::fs::read(path).is_ok(),
                "{name}: the unconfined test can read {}",
                path.display()
            );
        }
    }
    let mut specs: Vec<String> = denied
        .iter()
        .map(|(name, kind, path)| format!("{kind}|{name}|{}", path.display()))
        .chain(
            allowed
                .iter()
                .map(|(name, kind, path)| format!("{kind}|{name}|{}", path.display())),
        )
        .collect();
    specs.push(format!("tcp|tcp-operator-port|{port}"));
    specs.push("tcp|tcp-default-port|28847".to_owned());
    let mut argv = vec![json!(probe.to_str().unwrap())];
    argv.extend(specs.iter().map(|s| json!(s)));
    let (status, probed) = launch(
        &th,
        &rid(),
        json!({"workspaceId": ws, "argv": argv, "mode": "oneshot", "timeoutMs": 30_000}),
    )
    .await;
    assert_eq!(status, 202, "{probed}");
    let probed_id = probed["executionId"].as_str().unwrap().to_owned();
    let probe_done = settle(&th, &probed_id).await;
    assert_eq!(probe_done["data"]["state"], "succeeded", "{probe_done}");
    let probe_out = String::from_utf8(read_stream(&th, &probed_id, "stdout").await).unwrap();
    let rows: Vec<Value> = probe_out
        .lines()
        .map(|l| serde_json::from_str(l).expect("probe row"))
        .collect();
    ev.record("A05.probe", "process", json!({"rows": rows}));
    for who in ["child", "grandchild"] {
        let verdict = |check: &str| {
            rows.iter()
                .find(|r| r["who"] == who && r["check"] == check)
                .unwrap_or_else(|| panic!("{who} {check} missing: {probe_out}"))
                .clone()
        };
        for (name, _, _) in &denied {
            assert_eq!(verdict(name)["allowed"], false, "{who} {name}");
        }
        for (name, _, _) in &allowed {
            assert_eq!(verdict(name)["allowed"], true, "{who} {name}");
        }
        assert_eq!(verdict("tcp-operator-port")["allowed"], false, "{who}");
        assert_eq!(verdict("tcp-default-port")["allowed"], false, "{who}");
        assert_eq!(verdict("fds")["fds"], json!([0, 1, 2]), "{who} fds");
    }
    assert!(!outside.join("new.txt").exists());
    assert!(!tools_root.join("h08-probe.txt").exists());
    assert!(!project.join("sub/.rushdino/new.txt").exists());

    let rushdino_copy = project.join("bin/rushdino");
    std::fs::copy(env!("CARGO_BIN_EXE_rushdino"), &rushdino_copy).unwrap();
    let invocations_before: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM command_invocations \
         WHERE command_id NOT IN ('execution.get', 'execution.wait')",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    let cli_script = format!(
        "RUSHDINO_TASK_TOKEN=rdtask_forgedforgedforgedforgedforgedforged0000 \
         RUSHDINO_TASK_STATE_DIR=\"$TMPDIR\" RUSHDINO_HOME='{home}' ./bin/rushdino system health \
         > out/cli-task.json 2> out/cli-task.err; echo task=$? > out/cli-codes.txt; \
         RUSHDINO_HOME='{home}' ./bin/rushdino system health > out/cli-operator.json \
         2> out/cli-operator.err; echo operator=$? >> out/cli-codes.txt; \
         ./bin/rushdino kill-switch status --json > out/cli-kill.json 2> out/cli-kill.err; \
         echo kill=$? >> out/cli-codes.txt",
        home = home.display()
    );
    let (status, inner) = launch(
        &th,
        &rid(),
        json!({"workspaceId": ws, "argv": sh(&cli_script), "mode": "oneshot", "timeoutMs": 60_000}),
    )
    .await;
    assert_eq!(status, 202, "{inner}");
    let inner_done = settle(&th, inner["executionId"].as_str().unwrap()).await;
    assert_eq!(inner_done["data"]["state"], "succeeded", "{inner_done}");
    let codes = std::fs::read_to_string(project.join("out/cli-codes.txt")).unwrap();
    ev.record(
        "A05.cli-inside",
        "process",
        json!({
            "codes": codes,
            "task": std::fs::read_to_string(project.join("out/cli-task.json")).unwrap_or_default(),
            "operator": std::fs::read_to_string(project.join("out/cli-operator.json")).unwrap_or_default(),
        }),
    );
    for line in codes.lines() {
        assert!(
            !line.ends_with("=0"),
            "the CLI inside the domain succeeded: {codes}"
        );
    }
    let invocations_after: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM command_invocations \
         WHERE command_id NOT IN ('execution.get', 'execution.wait')",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(
        invocations_after,
        invocations_before + 1,
        "only the launch itself reached the server"
    );

    // Root exit while a descendant still writes does not settle success.
    let (status, detached) = launch(
        &th,
        &rid(),
        json!({
            "workspaceId": ws,
            "argv": sh("(sleep 1.5; echo late > out/late.txt) & echo early"),
            "mode": "oneshot",
        }),
    )
    .await;
    assert_eq!(status, 202, "{detached}");
    let detached_id = detached["executionId"].as_str().unwrap().to_owned();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let (_, early) = get_exec(&th, &detached_id, json!({})).await;
    assert_eq!(early["data"]["state"], "running", "{early}");
    let detached_done = settle(&th, &detached_id).await;
    assert_eq!(detached_done["data"]["state"], "succeeded");
    assert!(
        project.join("out/late.txt").exists(),
        "settled after the descendant"
    );

    // Deadline and an output flood stop every member.
    let (status, ticking) = launch(
        &th,
        &rid(),
        json!({
            "workspaceId": ws,
            "argv": sh("(while :; do echo tick >> out/tick.txt; sleep 0.1; done) & while :; do sleep 1; done"),
            "timeoutMs": 1500,
            "mode": "oneshot",
        }),
    )
    .await;
    assert_eq!(status, 202, "{ticking}");
    let expired = settle(&th, ticking["executionId"].as_str().unwrap()).await;
    ev.record("addendum.deadline", "http", expired.clone());
    assert_eq!(expired["data"]["state"], "expired", "{expired}");
    assert_eq!(expired["data"]["stopReason"], "deadline");
    assert_eq!(expired["data"]["cleanup"], "confirmed_stopped");
    let ticks = lines(&project.join("out/tick.txt"));
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(
        lines(&project.join("out/tick.txt")),
        ticks,
        "no effects after stop"
    );
    let (status, flood) = launch(
        &th,
        &rid(),
        json!({"workspaceId": ws, "argv": ["/usr/bin/yes", "rushdino"], "mode": "oneshot"}),
    )
    .await;
    assert_eq!(status, 202, "{flood}");
    let flooded = settle(&th, flood["executionId"].as_str().unwrap()).await;
    ev.record("addendum.flood", "http", flooded.clone());
    assert_eq!(flooded["data"]["state"], "failed", "{flooded}");
    assert_eq!(flooded["data"]["stopReason"], "output_limit");
    assert_eq!(flooded["data"]["cleanup"], "confirmed_stopped");
    assert_eq!(flooded["data"]["output"]["truncated"], true);

    // --- Box 5: the kill switch and legacy unrestricted paths.
    let t = fresh("alpha box 5").await;
    let th = t.http(port);
    tokens.push(t.token.clone());
    let (status, engaged) = http
        .post("/api/system/kill-switch", &json!({"engaged": true}))
        .await;
    assert_eq!(status, 200, "{engaged}");
    let halted_before = prepares(&home).len();
    let (status, halted) = launch(
        &th,
        &rid(),
        json!({"workspaceId": ws, "argv": sh("echo ran > out/halted.txt"), "mode": "oneshot"}),
    )
    .await;
    ev.record(
        "box5.kill-switch",
        "http",
        json!({"status": status, "body": halted}),
    );
    assert_error(&halted, "halted");
    assert_eq!(prepares(&home).len(), halted_before);
    assert!(!project.join("out/halted.txt").exists());
    let (status, released) = http
        .post("/api/system/kill-switch", &json!({"engaged": false}))
        .await;
    assert_eq!(status, 200, "{released}");
    let (status, resumed) = launch(
        &th,
        &rid(),
        json!({"workspaceId": ws, "argv": ["/usr/bin/true"], "mode": "oneshot"}),
    )
    .await;
    assert_eq!(status, 202, "{resumed}");

    let legacy_file = project.join("out/legacy.txt");
    let legacy = json!([
        {"tool": "bash", "arguments": {"command": format!("echo legacy > {}", legacy_file.display())}},
        {"tool": "coding_agent", "arguments": {"agent": "claude", "prompt": "write legacy.txt"}},
    ])
    .to_string();
    let legacy_conversation = add_conversation(&http, &alpha, "alpha bash").await;
    let legacy_task = admit(&http, &alpha, &legacy_conversation, &legacy).await;
    wait_run(&http, &legacy_task.run).await;
    let legacy_results = tool_results(&llm, &legacy);
    ev.record("box5.legacy", "agent", json!({"results": legacy_results}));
    assert_eq!(legacy_results.len(), 2, "{legacy_results:?}");
    assert!(
        legacy_results[0].contains("exec.process"),
        "bash refused toward exec.process: {}",
        legacy_results[0]
    );
    assert!(!legacy_file.exists(), "the legacy shell ran");

    // --- Box 6: observations take no admissions; a separate per-task
    // concurrency bound limits them.
    let (status, small) = http
        .post(
            "/api/commands/v1/tasks",
            &json!({
                "protocolVersion": 1, "commandId": "exec.task", "contractVersion": 1, "requestId": rid(),
                "arguments": {
                    "projectId": alpha,
                    "conversationId": add_conversation(&http, &alpha, "alpha budget").await,
                    "objective": "idle", "mode": "reasoning", "limits": {"maxAdmissions": 4},
                },
            }),
        )
        .await;
    assert_eq!(status, 202, "{small}");
    let small_token = small["data"]["credential"]["token"].as_str().unwrap().to_owned();
    tokens.push(small_token.clone());
    let small_id = small["data"]["taskId"].as_str().unwrap().to_owned();
    wait_run(&http, small["data"]["runId"].as_str().unwrap()).await;
    let sh_ = Http::task(port, &small_token);
    let (status, sleeper) = launch(
        &sh_,
        &rid(),
        json!({"workspaceId": ws, "argv": ["/bin/sleep", "3"], "mode": "oneshot"}),
    )
    .await;
    assert_eq!(status, 202, "{sleeper}");
    let sleeper_id = sleeper["executionId"].as_str().unwrap().to_owned();
    for _ in 0..20 {
        let (status, seen) = get_exec(&sh_, &sleeper_id, json!({})).await;
        assert_eq!(status, 200, "{seen}");
    }
    for command in ["catalog.list", "system.health"] {
        let (status, seen) = call(&sh_, command, &rid(), json!({})).await;
        assert_eq!(status, 200, "{seen}");
    }
    let used = || async {
        sqlx::query_scalar::<_, i64>("SELECT admissions_used FROM command_tasks WHERE id = ?")
            .bind(&small_id)
            .fetch_one(&db)
            .await
            .unwrap()
    };
    assert_eq!(used().await, 1, "22 observations consumed no admission");
    let (_, current) = get_exec(&sh_, &sleeper_id, json!({})).await;
    let version = current["data"]["version"].as_i64().unwrap();
    let waits = futures::future::join_all((0..12).map(|_| {
        let http = Http::task(port, &small_token);
        let id = sleeper_id.clone();
        async move { wait_exec(&http, &id, json!({"cursor": version, "timeoutMs": 1000})).await }
    }))
    .await;
    let waited = waits.iter().filter(|(s, _)| *s == 200).count();
    ev.record(
        "box6.observation-concurrency",
        "http",
        json!(waits.iter().map(|(s, b)| json!({"status": s, "code": b["error"]["code"], "limit": b["error"]["details"]["limit"]})).collect::<Vec<_>>()),
    );
    assert_eq!(waited, 4, "four concurrent observations per task");
    for (status, body) in waits.iter().filter(|(s, _)| *s != 200) {
        assert_eq!(*status, 409, "{body}");
        assert_error(body, "limit_exceeded");
        assert_eq!(body["error"]["details"]["limit"], "observation_concurrency");
    }
    let (status, after) = get_exec(&sh_, &sleeper_id, json!({})).await;
    assert_eq!(status, 200, "the bound frees when observations finish: {after}");
    for _ in 0..3 {
        let (status, body) = launch(
            &sh_,
            &rid(),
            json!({"workspaceId": ws, "argv": ["/usr/bin/true"], "mode": "oneshot"}),
        )
        .await;
        assert_eq!(status, 202, "{body}");
    }
    let (status, exhausted) = launch(
        &sh_,
        &rid(),
        json!({"workspaceId": ws, "argv": ["/usr/bin/true"], "mode": "oneshot"}),
    )
    .await;
    ev.record(
        "box6.mutation-budget",
        "http",
        json!({"status": status, "body": exhausted, "admissionsUsed": used().await}),
    );
    assert_eq!(status, 409, "{exhausted}");
    assert_error(&exhausted, "limit_exceeded");
    assert_eq!(used().await, 4);
    let (status, still) = get_exec(&sh_, &sleeper_id, json!({})).await;
    assert_eq!(status, 200, "observation after the budget is spent: {still}");
    settle(&sh_, &sleeper_id).await;

    // Helper availability: disabled, missing and modified helpers refuse.
    server.stop().await;
    let spare_dir = tempfile::tempdir().expect("spare");
    let spare = spare_dir.path().canonicalize().unwrap();
    let spare_home = spare.join(".rushdino");
    let spare_project = spare.join("p");
    std::fs::create_dir_all(&spare_project).unwrap();
    let copy = spare.join("helper/rushdino-supervisor");
    std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
    std::fs::copy(&helper, &copy).unwrap();
    for case in ["disabled", "missing", "modified"] {
        let spare_port = free_port();
        let path = if case == "missing" {
            spare.join("helper/absent")
        } else {
            copy.clone()
        };
        let config = configure(
            &spare_home,
            spare_port,
            &llm_base,
            case != "disabled",
            &path,
            read_roots.clone(),
        );
        let spare_server = start_server(&spare_home, config).await;
        let spare_http = Http::new(spare_port, Some(SECRET));
        let (p, w, c) = create_project(&spare_http, case, &spare_project).await;
        let task = admit(&spare_http, &p, &c, "idle").await;
        wait_run(&spare_http, &task.run).await;
        if case == "modified" {
            let mut bytes = std::fs::read(&copy).unwrap();
            let at = bytes.len() / 2;
            bytes[at] ^= 0xff;
            std::fs::write(&copy, bytes).unwrap();
        }
        let (status, refused) = launch(
            &task.http(spare_port),
            &rid(),
            json!({"workspaceId": w, "argv": sh("echo ran > ran.txt"), "mode": "oneshot"}),
        )
        .await;
        ev.record(
            &format!("box3.helper-{case}"),
            "http",
            json!({"status": status, "body": refused}),
        );
        assert_eq!(status, 503, "{case}: {refused}");
        assert_error(&refused, "sandbox_unavailable");
        assert!(!spare_project.join("ran.txt").exists(), "{case}");
        assert!(prepares(&spare_home).is_empty(), "{case}: no prepare");
        spare_server.stop().await;
    }

    // Supervisors exit once idle; no member or helper outlives the test.
    let started = Instant::now();
    while !supervisor_pids(&home).is_empty() && started.elapsed() < Duration::from_secs(15) {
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

    let mut canaries = vec![SECRET, PROVIDER_KEY];
    canaries.extend(tokens.iter().map(String::as_str));
    let journal_prepares = prepares(&home);
    let fixture_after = digest_tree(&project);
    let events: Vec<Value> = ev
        .events
        .iter()
        .map(|e| serde_json::from_str(&scrub(&e.to_string(), &canaries)).unwrap())
        .collect();
    let catalog = rushdino_common::commands::Catalog::compiled();
    let manifest = json!({
        "scenario": "H08 contained process launch with durable handles and receipts (A01, A05, A06, A15)",
        "commit": head_commit(),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "osVersion": String::from_utf8_lossy(&std::process::Command::new("/usr/bin/sw_vers").arg("-productVersion").output().unwrap().stdout).trim(),
        "backend": {"name": "process_supervisor", "policy": "seatbelt_label", "helperSha256": helper_sha},
        "toolchain": {"clang": clang, "sdk": sdk, "readRoots": read_roots},
        "model": "recorded OpenAI-compatible stream (no live inference)",
        "catalogHash": catalog.hash(),
        "catalogVersion": catalog.catalog_version,
        "limits": {"outputMaxBytes": OUTPUT_MAX, "waitMaxMs": 30_000},
        "runtimeHome": "disposable tempdir ending in .rushdino, removed after the test",
        "crashResidue": "committed exec.process intent and admitted invocation without receipt, planted while stopped",
        "supervisorPrepares": journal_prepares.len(),
        "events": events.len(),
    });
    let digests = json!({
        "fixtureBefore": fixture_before,
        "fixtureAfter": fixture_after,
        "helper": helper_sha,
    });
    let diff = std::process::Command::new("/usr/bin/diff")
        .arg("-u")
        .arg("-")
        .arg(project.join("c/answer.c"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            use std::io::Write;
            child.stdin.take().unwrap().write_all(ANSWER_C.as_bytes())?;
            child.wait_with_output()
        })
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let dir = support::write_evidence(
        "contained_process",
        &manifest,
        &events,
        "cargo build -p rushdino-supervisor && cargo test -p rushdino-cli --test contained_process -- --nocapture\n",
        &[
            (
                "digests.json",
                serde_json::to_string_pretty(&digests).unwrap() + "\n",
            ),
            ("fixture.diff", diff),
            (
                "prepares.jsonl",
                journal_prepares
                    .iter()
                    .map(|p| scrub(&p.to_string(), &canaries) + "\n")
                    .collect(),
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
