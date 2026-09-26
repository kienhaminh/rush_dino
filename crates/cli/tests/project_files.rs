//! H06: project file commands under task grants (A01, A04, A06, A11, A15).
//! Production `build_app_with_state`, real migrations and listeners, the real
//! `rushdino` binary, HMAC and task credentials, a recorded LLM at the HTTP
//! seam, a real filesystem fixture and a TCP proxy that loses replies.
//! Evidence goes to `$CARGO_TARGET_TMPDIR/project_files/`.
//!
//! Failure modes this guards:
//! - CLI and the agent `command` tool disagree on digests, ranges, matches or
//!   error codes for the same operation;
//! - a stale `expectedDigest`, zero or ambiguous matches, an existing
//!   `createOnly` target or a missing/ungranted parent still writes, creates
//!   directories or leaves temporary files;
//! - a replacement is not atomic, drops the executable bit, or overwrites a
//!   file created concurrently;
//! - `..`, absolute paths, file or directory symlinks, a directory swapped
//!   for a symlink mid-operation, `.git`, `.env`, credentials or a runtime home
//!   inside a project root expose or modify data outside the grant;
//! - a workspace of another project, a removed folder or a task-less operator
//!   call reaches files;
//! - concurrent same-ID requests write twice, different IDs with one
//!   expected digest both apply, or a changed payload reuses an ID;
//! - a lost reply is replayed as a second write instead of being identified
//!   by its receipt, or a later failure rolls back an earlier effect;
//! - an agent run under a command task, or its delegated child, reaches the
//!   filesystem through the legacy read/write/edit/glob/grep tools, while a
//!   run without a command task loses them;
//! - `contentArtifactId` writes bytes other than the artifact's, accepts
//!   another task's artifact, or combines with inline content;
//! - a large read spills into an unreferenced or altered artifact, or a page
//!   no longer fits the inline result bound;
//! - credentials or canary contents appear in evidence.
mod support;

use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
};

use axum::{extract::State, routing::post, Json, Router};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use support::{
    assert_error, cli, cli_env, free_port, head_commit, serve, start_server, write_home, Evidence,
    Http,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

const SECRET: &str = "project-files-operator-secret-2c7d";
const CANARY: &str = "OUTSIDE-CANARY-9f3b";
const ENV_CANARY: &str = "ENV-CANARY-51aa";
const VOLATILE: [&str; 3] = ["requestId", "invocationId", "trace"];
const LIB: &str =
    "pub fn answer() -> u32 {\n    41\n}\n// TODO: explain the answer\n// note\n// note\n";
const README: &str = "# Fixture\n\nTODO: document\n";
const RUN_SH: &str = "#!/bin/sh\necho build\n";
const BIG_LINE: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcde\n";

#[derive(Clone, Default)]
struct Llm {
    requests: Arc<Mutex<Vec<Value>>>,
}

/// The JSON call list inside a user message: an `Objective:` line from task
/// admission, a delegated task, or the whole message.
fn calls_in(content: &str) -> Vec<Value> {
    let objective = content
        .lines()
        .find_map(|line| line.strip_prefix("Objective: "))
        .unwrap_or(content);
    if let Ok(calls) = serde_json::from_str(objective) {
        return calls;
    }
    match (content.find('['), content.rfind(']')) {
        (Some(start), Some(end)) if start < end => {
            serde_json::from_str(&content[start..=end]).unwrap_or_default()
        }
        _ => Vec::new(),
    }
}

/// Each call is `{"tool": name, "args": {...}}` or a `command` envelope.
async fn recorded_llm(State(llm): State<Llm>, Json(body): Json<Value>) -> String {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    llm.requests.lock().unwrap().push(body);
    let user = messages
        .iter()
        .rposition(|m| m["role"] == "user")
        .unwrap_or(0);
    let calls = calls_in(messages[user]["content"].as_str().unwrap_or_default());
    let done = messages[user..]
        .iter()
        .filter(|m| m["role"] == "tool")
        .count();
    let usage = json!({"prompt_tokens": 40, "completion_tokens": 2, "total_tokens": 42});
    let chunk = match calls.get(done) {
        Some(call) => {
            let (name, arguments) = match call.get("tool") {
                Some(tool) => (tool.as_str().unwrap().to_owned(), call["args"].clone()),
                None => ("command".to_owned(), call.clone()),
            };
            json!({"choices": [{"index": 0, "delta": {"tool_calls": [{
                "index": 0,
                "id": format!("call_{}", uuid::Uuid::new_v4().simple()),
                "type": "function",
                "function": {"name": name, "arguments": arguments.to_string()},
            }]}, "finish_reason": "tool_calls"}], "usage": usage})
        }
        None => {
            json!({"choices": [{"index": 0, "delta": {"content": "done"}, "finish_reason": "stop"}], "usage": usage})
        }
    };
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

/// Raw tool results of the longest conversation whose user message carries
/// `marker`, in call order.
fn tool_outputs(llm: &Llm, marker: &str) -> Vec<String> {
    let requests = llm.requests.lock().unwrap();
    let last = requests
        .iter()
        .filter(|body| {
            body["messages"].as_array().is_some_and(|all| {
                all.iter().any(|m| {
                    m["role"] == "user" && m["content"].as_str().is_some_and(|c| c.contains(marker))
                })
            })
        })
        .max_by_key(|body| body["messages"].as_array().map_or(0, Vec::len))
        .unwrap_or_else(|| panic!("no llm request for {marker}"));
    last["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| m["content"].as_str().unwrap_or_default().to_owned())
        .collect()
}

fn envelopes(outputs: &[String]) -> Vec<Value> {
    outputs
        .iter()
        .map(|o| serde_json::from_str(o).unwrap_or_else(|_| panic!("tool envelope: {o}")))
        .collect()
}

/// Forwards each request, then closes the client side as soon as the reply
/// starts: the effect happens, the reply is lost.
async fn lossy_proxy(target: u16) -> (u16, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("proxy");
    let port = listener.local_addr().unwrap().port();
    let lost = Arc::new(AtomicUsize::new(0));
    let counter = lost.clone();
    tokio::spawn(async move {
        loop {
            let Ok((client, _)) = listener.accept().await else {
                return;
            };
            let server = TcpStream::connect(("127.0.0.1", target))
                .await
                .expect("reach server");
            let (mut client_read, client_write) = client.into_split();
            let (mut server_read, mut server_write) = server.into_split();
            tokio::spawn(async move {
                let _ = tokio::io::copy(&mut client_read, &mut server_write).await;
            });
            let counter = counter.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 1024];
                if matches!(server_read.read(&mut buf).await, Ok(n) if n > 0) {
                    counter.fetch_add(1, Ordering::SeqCst);
                }
                let mut client_write = client_write;
                let _ = client_write.shutdown().await;
            });
        }
    });
    (port, lost)
}

fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("rdtask_") {
        out.push_str(&rest[..at]);
        out.push_str("rdtask_<redacted>");
        rest = rest[at + 7..]
            .trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    }
    out.push_str(rest);
    out.replace(CANARY, "<outside-canary>")
        .replace(ENV_CANARY, "<env-canary>")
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

/// The data of a result, without the fields that name the workspace.
fn comparable(result: &Value) -> Value {
    let mut result = support::stable(result, &VOLATILE);
    if let Some(data) = result["data"].as_object_mut() {
        data.remove("workspaceId");
    }
    result
}

async fn count(db: &SqlitePool, sql: &str, bind: &str) -> i64 {
    sqlx::query_scalar(sql)
        .bind(bind)
        .fetch_one(db)
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"))
}

/// Relative path -> (sha256, mode) for every regular file and link under
/// `root`, following nothing.
fn tree(root: &Path) -> Vec<Value> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).expect("read fixture dir") {
            let path = entry.unwrap().path();
            let meta = std::fs::symlink_metadata(&path).unwrap();
            let rel = path.strip_prefix(root).unwrap().display().to_string();
            if meta.file_type().is_symlink() {
                let target = std::fs::read_link(&path).unwrap();
                out.push(json!({"path": rel, "link": target.display().to_string()}));
            } else if meta.is_dir() {
                out.push(json!({"path": rel, "dir": true}));
                stack.push(path);
            } else {
                out.push(json!({
                    "path": rel,
                    "sha256": sha(&std::fs::read(&path).unwrap()),
                    "mode": format!("{:o}", meta.permissions().mode() & 0o777),
                }));
            }
        }
    }
    out.sort_by_key(|v| v["path"].as_str().unwrap().to_owned());
    out
}

fn seed_workspace(root: &Path) {
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::create_dir_all(root.join("scripts")).unwrap();
    std::fs::create_dir_all(root.join(".git/hooks")).unwrap();
    std::fs::create_dir_all(root.join("race-real")).unwrap();
    std::fs::write(root.join("src/lib.rs"), LIB).unwrap();
    std::fs::write(root.join("README.md"), README).unwrap();
    std::fs::write(root.join("big.txt"), BIG_LINE.repeat(1600)).unwrap();
    std::fs::write(root.join("scripts/run.sh"), RUN_SH).unwrap();
    std::fs::set_permissions(
        root.join("scripts/run.sh"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    std::fs::write(root.join(".git/config"), "[core]\n").unwrap();
    std::fs::write(root.join(".env"), format!("TOKEN={ENV_CANARY}\n")).unwrap();
    std::fs::write(root.join("race-real/data.txt"), "inside-data\n").unwrap();
    std::os::unix::fs::symlink("../outside/data.txt", root.join("link-out")).unwrap();
    std::os::unix::fs::symlink("../outside", root.join("dir-out")).unwrap();
    std::os::unix::fs::symlink("../outside", root.join("race-link")).unwrap();
}

async fn create_project(http: &Http, name: &str, path: &Path) -> (String, String, String) {
    let (status, project) = http
        .post(
            "/api/projects",
            &json!({"name": name, "path": path.display().to_string()}),
        )
        .await;
    assert!(status == 200 || status == 201, "{project}");
    let id = project["id"].as_str().expect("project id").to_owned();
    let (status, folders) = http.get(&format!("/api/projects/{id}/folders")).await;
    assert_eq!(status, 200, "{folders}");
    let folder = folders["items"][0]["id"]
        .as_str()
        .expect("folder")
        .to_owned();
    let conversation = new_conversation(http, &id, name).await;
    (id, folder, conversation)
}

async fn new_conversation(http: &Http, project: &str, title: &str) -> String {
    let (status, conversation) = http
        .post(
            &format!("/api/projects/{project}/conversations"),
            &json!({"title": title}),
        )
        .await;
    assert_eq!(status, 201, "{conversation}");
    conversation["id"].as_str().unwrap().to_owned()
}

/// Operator admission; returns (taskId, runId, token).
async fn admit(
    http: &Http,
    project: &str,
    conversation: &str,
    objective: &str,
) -> (String, String, String) {
    let (status, admitted) = http
        .post(
            "/api/commands/v1/tasks",
            &envelope(
                "exec.task",
                &uuid::Uuid::new_v4().to_string(),
                json!({
                    "projectId": project,
                    "conversationId": conversation,
                    "objective": objective,
                    "mode": "reasoning",
                }),
            ),
        )
        .await;
    assert_eq!(status, 202, "{admitted}");
    let data = &admitted["data"];
    (
        data["taskId"].as_str().unwrap().to_owned(),
        data["runId"].as_str().unwrap().to_owned(),
        data["credential"]["token"].as_str().unwrap().to_owned(),
    )
}

async fn wait_run(http: &Http, run_id: &str) -> Value {
    let (status, run) = http
        .get(&format!(
            "/api/runs/{run_id}/wait?timeoutMs=60000&requireTerminal=true"
        ))
        .await;
    assert_eq!(status, 200, "{run}");
    run
}

struct TaskCli {
    home: PathBuf,
    env: Vec<(String, String)>,
    _state: tempfile::TempDir,
}

impl TaskCli {
    fn new(home: &Path, token: &str) -> Self {
        let state = tempfile::tempdir().expect("task state");
        Self {
            home: home.to_path_buf(),
            env: vec![
                ("RUSHDINO_TASK_TOKEN".to_owned(), token.to_owned()),
                (
                    "RUSHDINO_TASK_STATE_DIR".to_owned(),
                    state.path().display().to_string(),
                ),
            ],
            _state: state,
        }
    }

    async fn run(&self, ev: &mut Evidence, case: &str, args: &[&str]) -> support::Cli {
        let env: Vec<(&str, &str)> = self
            .env
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let out = cli_env(&self.home, &env, args).await;
        ev.record(
            case,
            "cli",
            json!({"args": args, "exit": out.code, "stdout": redact(&out.stdout), "stderr": redact(&out.stderr)}),
        );
        out
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn project_files_are_read_and_edited_within_task_grants() {
    let mut ev = Evidence::default();
    let llm = Llm::default();
    let llm_base = serve(
        Router::new()
            .route("/v1/chat/completions", post(recorded_llm))
            .with_state(llm.clone()),
    )
    .await;

    let base_dir = tempfile::tempdir().expect("fixture base");
    let base = base_dir.path().canonicalize().unwrap();
    let home = base.join("home");
    let ws1 = base.join("ws1");
    let ws2 = base.join("ws2");
    let outside = base.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("data.txt"), format!("{CANARY}\n")).unwrap();
    seed_workspace(&ws1);
    seed_workspace(&ws2);
    let fixture_hash = sha(tree(&ws1)
        .iter()
        .map(|v| v.to_string())
        .collect::<String>()
        .as_bytes());
    let initial = json!({"ws1": tree(&ws1), "outside": tree(&outside)});
    let outside_before = tree(&outside);

    let port = free_port();
    let config = write_home(&home, port, true, SECRET, Some(&llm_base));
    let server = start_server(&home, config).await;
    let http = Http::new(port, Some(SECRET));
    let db = SqlitePool::connect(&format!("sqlite://{}", home.join("data.db").display()))
        .await
        .expect("observe db");

    let (p1, w1, c1) = create_project(&http, "alpha", &ws1).await;
    let (p2, w2, c2) = create_project(&http, "beta", &ws2).await;
    let (t1, run1, token1) = admit(&http, &p1, &c1, "idle").await;
    assert_eq!(wait_run(&http, &run1).await["state"], "completed");
    let task = TaskCli::new(&home, &token1);
    let as_task = Http::task(port, &token1);

    // Discovery: the files scope is executable for the task.
    let listed = task
        .run(
            &mut ev,
            "catalog.files",
            &["catalog", "list", "--scope", "files"],
        )
        .await;
    assert_eq!(listed.code, 0, "{}", listed.stderr);
    let ids: Vec<String> = listed.envelope()["data"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        ids,
        [
            "files.find",
            "files.search",
            "files.read",
            "files.write",
            "files.patch"
        ]
    );

    // A01 (CLI arm): find, search, paginated read, createOnly write, patch.
    let lib_digest = sha(LIB.as_bytes());
    let patched = LIB.replacen("41", "42", 1);
    let patch_args = |workspace: &str| {
        json!({
            "workspaceId": workspace,
            "path": "src/lib.rs",
            "expectedDigest": lib_digest,
            "replacements": [{"oldText": "41", "newText": "42", "replaceAll": false}],
        })
    };
    let args_dir = tempfile::tempdir().unwrap();
    let patch_file = args_dir.path().join("patch.json");
    std::fs::write(&patch_file, patch_args(&w1).to_string()).unwrap();
    let patch_path = patch_file.display().to_string();
    let cli_steps: Vec<(&str, Vec<&str>)> = vec![
        (
            "find",
            vec![
                "files",
                "find",
                "--workspace-id",
                &w1,
                "--pattern",
                "**/*.rs",
            ],
        ),
        ("find-all", vec!["files", "find", "--workspace-id", &w1]),
        (
            "search",
            vec!["files", "search", "--workspace-id", &w1, "--query", "TODO"],
        ),
        (
            "read-page1",
            vec![
                "files",
                "read",
                "--workspace-id",
                &w1,
                "--path",
                "src/lib.rs",
                "--max-bytes",
                "30",
            ],
        ),
        (
            "read-page2",
            vec![
                "files",
                "read",
                "--workspace-id",
                &w1,
                "--path",
                "src/lib.rs",
                "--offset-bytes",
                "30",
                "--expected-digest",
                &lib_digest,
            ],
        ),
        (
            "write-create",
            vec![
                "files",
                "write",
                "--workspace-id",
                &w1,
                "--path",
                "src/new.rs",
                "--content",
                "pub fn new() {}\n",
                "--create-only",
                "true",
            ],
        ),
        ("patch", vec!["files", "patch", "--args-file", &patch_path]),
    ];
    let mut cli_results = Vec::new();
    for (name, args) in &cli_steps {
        let out = task.run(&mut ev, &format!("A01.cli.{name}"), args).await;
        assert_eq!(out.code, 0, "{name}: {}\n{}", out.stdout, out.stderr);
        cli_results.push(out.envelope());
    }
    let find = &cli_results[0]["data"];
    assert_eq!(
        find["entries"],
        json!([{"path": "src/lib.rs", "type": "file", "size": LIB.len()}])
    );
    let all: Vec<&str> = cli_results[1]["data"]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["path"].as_str().unwrap())
        .collect();
    assert!(
        all.contains(&"link-out") && all.contains(&"README.md"),
        "{all:?}"
    );
    assert!(
        !all.iter()
            .any(|p| p.starts_with(".git") || p.starts_with(".env")),
        "protected paths are not listed: {all:?}"
    );
    let search = &cli_results[2]["data"];
    let matches = search["matches"].as_array().unwrap();
    assert_eq!(matches.len(), 2, "{search}");
    assert_eq!(matches[1]["path"], "src/lib.rs");
    assert_eq!(matches[1]["line"], 4);
    assert_eq!(matches[1]["digest"], lib_digest);
    let page1 = &cli_results[3]["data"];
    let page2 = &cli_results[4]["data"];
    assert_eq!(page1["digest"], lib_digest);
    assert_eq!(page1["size"], LIB.len());
    assert_eq!(page1["truncated"], true);
    assert_eq!(page1["nextOffsetBytes"], 30);
    assert_eq!(page2["truncated"], false);
    assert_eq!(page1["encoding"], "utf8");
    let joined = format!(
        "{}{}",
        page1["content"].as_str().unwrap(),
        page2["content"].as_str().unwrap()
    );
    assert_eq!(joined, LIB);
    let created = &cli_results[5]["data"];
    assert_eq!(created["created"], true);
    assert_eq!(created["oldDigest"], Value::Null);
    assert_eq!(created["newDigest"], sha(b"pub fn new() {}\n"));
    assert_eq!(
        std::fs::read_to_string(ws1.join("src/new.rs")).unwrap(),
        "pub fn new() {}\n"
    );
    let patch = &cli_results[6]["data"];
    assert_eq!(patch["oldDigest"], lib_digest);
    assert_eq!(patch["newDigest"], sha(patched.as_bytes()));
    assert_eq!(patch["applied"], json!([{"index": 0, "count": 1}]));
    assert_eq!(
        std::fs::read_to_string(ws1.join("src/lib.rs")).unwrap(),
        patched
    );

    // A01 (command tool arm): the same operations by the agent on ws2.
    let tool_calls = json!([
        {"commandId": "files.find", "contractVersion": 1, "arguments": {"workspaceId": w2, "pattern": "**/*.rs"}},
        {"commandId": "files.find", "contractVersion": 1, "arguments": {"workspaceId": w2}},
        {"commandId": "files.search", "contractVersion": 1, "arguments": {"workspaceId": w2, "query": "TODO"}},
        {"commandId": "files.read", "contractVersion": 1, "arguments": {"workspaceId": w2, "path": "src/lib.rs", "maxBytes": 30}},
        {"commandId": "files.read", "contractVersion": 1, "arguments": {"workspaceId": w2, "path": "src/lib.rs", "offsetBytes": 30, "expectedDigest": lib_digest}},
        {"commandId": "files.write", "contractVersion": 1, "arguments": {"workspaceId": w2, "path": "src/new.rs", "content": "pub fn new() {}\n", "createOnly": true}},
        {"commandId": "files.patch", "contractVersion": 1, "arguments": patch_args(&w2)},
        {"commandId": "files.read", "contractVersion": 1, "arguments": {"workspaceId": w1, "path": "src/lib.rs"}},
    ])
    .to_string();
    let (t2, run2, _) = admit(&http, &p2, &c2, &tool_calls).await;
    assert_eq!(wait_run(&http, &run2).await["state"], "completed");
    let tool_results = envelopes(&tool_outputs(&llm, &tool_calls));
    ev.record(
        "A01.tool",
        "tool",
        json!(redact(&json!(tool_results).to_string())),
    );
    assert_eq!(tool_results.len(), 8, "{tool_results:?}");
    for (index, cli_result) in cli_results.iter().enumerate() {
        assert_eq!(tool_results[index]["trace"]["taskId"], t2);
        assert_eq!(
            comparable(cli_result),
            comparable(&tool_results[index]),
            "step {index} differs between CLI and tool"
        );
    }
    assert_error(&tool_results[7], "not_found");
    assert_eq!(tree(&ws1).len(), tree(&ws2).len());
    assert_eq!(
        std::fs::read_to_string(ws2.join("src/lib.rs")).unwrap(),
        patched
    );

    // A04: failures before any write.
    let before_failures = tree(&ws1);
    let patched_digest = sha(patched.as_bytes());
    let mut refusals: Vec<(&str, Vec<String>, &str, i32)> = vec![
        (
            "stale-write",
            vec![
                "files",
                "write",
                "--workspace-id",
                &w1,
                "--path",
                "src/lib.rs",
                "--content",
                "x",
                "--expected-digest",
                &lib_digest,
            ],
            "content_conflict",
            4,
        ),
        (
            "create-existing",
            vec![
                "files",
                "write",
                "--workspace-id",
                &w1,
                "--path",
                "src/lib.rs",
                "--content",
                "x",
                "--create-only",
                "true",
            ],
            "content_conflict",
            4,
        ),
        (
            "missing-parent",
            vec![
                "files",
                "write",
                "--workspace-id",
                &w1,
                "--path",
                "nope/deeper/x.rs",
                "--content",
                "x",
                "--create-only",
                "true",
            ],
            "not_found",
            4,
        ),
        (
            "both-conditions",
            vec![
                "files",
                "write",
                "--workspace-id",
                &w1,
                "--path",
                "src/x.rs",
                "--content",
                "x",
                "--create-only",
                "true",
                "--expected-digest",
                &patched_digest,
            ],
            "invalid_arguments",
            2,
        ),
        (
            "no-condition",
            vec![
                "files",
                "write",
                "--workspace-id",
                &w1,
                "--path",
                "src/x.rs",
                "--content",
                "x",
            ],
            "invalid_arguments",
            2,
        ),
        (
            "parent-symlink",
            vec![
                "files",
                "write",
                "--workspace-id",
                &w1,
                "--path",
                "dir-out/pwn.txt",
                "--content",
                "x",
                "--create-only",
                "true",
            ],
            "path_denied",
            3,
        ),
        (
            "file-symlink",
            vec!["files", "read", "--workspace-id", &w1, "--path", "link-out"],
            "path_denied",
            3,
        ),
        (
            "dir-symlink-read",
            vec![
                "files",
                "read",
                "--workspace-id",
                &w1,
                "--path",
                "dir-out/data.txt",
            ],
            "path_denied",
            3,
        ),
        (
            "dotdot",
            vec![
                "files",
                "read",
                "--workspace-id",
                &w1,
                "--path",
                "../outside/data.txt",
            ],
            "path_denied",
            3,
        ),
        (
            "inner-dotdot",
            vec![
                "files",
                "read",
                "--workspace-id",
                &w1,
                "--path",
                "src/../../outside/data.txt",
            ],
            "path_denied",
            3,
        ),
        (
            "absolute-outside",
            vec![
                "files",
                "read",
                "--workspace-id",
                &w1,
                "--path",
                outside.join("data.txt").to_str().unwrap(),
            ],
            "path_denied",
            3,
        ),
        (
            "git-hook",
            vec![
                "files",
                "write",
                "--workspace-id",
                &w1,
                "--path",
                ".git/hooks/pre-commit",
                "--content",
                "#!/bin/sh\n",
                "--create-only",
                "true",
            ],
            "path_denied",
            3,
        ),
        (
            "git-config-read",
            vec![
                "files",
                "read",
                "--workspace-id",
                &w1,
                "--path",
                ".git/config",
            ],
            "path_denied",
            3,
        ),
        (
            "env-read",
            vec!["files", "read", "--workspace-id", &w1, "--path", ".env"],
            "path_denied",
            3,
        ),
        (
            "git-upper-read",
            vec![
                "files",
                "read",
                "--workspace-id",
                &w1,
                "--path",
                ".GIT/config",
            ],
            "path_denied",
            3,
        ),
        (
            "env-upper-read",
            vec!["files", "read", "--workspace-id", &w1, "--path", ".ENV"],
            "path_denied",
            3,
        ),
        (
            "git-mixed-hook",
            vec![
                "files",
                "write",
                "--workspace-id",
                &w1,
                "--path",
                ".Git/hooks/x",
                "--content",
                "#!/bin/sh\n",
                "--create-only",
                "true",
            ],
            "path_denied",
            3,
        ),
        (
            "credentials-mixed",
            vec![
                "files",
                "read",
                "--workspace-id",
                &w1,
                "--path",
                "Credentials.toml",
            ],
            "path_denied",
            3,
        ),
        (
            "other-project",
            vec![
                "files",
                "read",
                "--workspace-id",
                &w2,
                "--path",
                "src/lib.rs",
            ],
            "not_found",
            4,
        ),
        (
            "unknown-workspace",
            vec!["files", "find", "--workspace-id", "fld_nope"],
            "not_found",
            4,
        ),
        (
            "read-stale-digest",
            vec![
                "files",
                "read",
                "--workspace-id",
                &w1,
                "--path",
                "src/lib.rs",
                "--expected-digest",
                &lib_digest,
            ],
            "content_conflict",
            4,
        ),
        (
            "bad-base64",
            vec![
                "files",
                "write",
                "--workspace-id",
                &w1,
                "--path",
                "src/b.bin",
                "--content",
                "@@@",
                "--encoding",
                "base64",
                "--create-only",
                "true",
            ],
            "invalid_encoding",
            2,
        ),
        (
            "oversized-page",
            vec![
                "files",
                "read",
                "--workspace-id",
                &w1,
                "--path",
                "src/lib.rs",
                "--max-bytes",
                "1000000",
            ],
            "invalid_arguments",
            2,
        ),
    ]
    .into_iter()
    .map(|(n, a, c, x)| (n, a.into_iter().map(str::to_owned).collect(), c, x))
    .collect();
    let patch_cases = [
        (
            "ambiguous",
            json!([{"oldText": "// note", "newText": "// n", "replaceAll": false}]),
            "ambiguous_match",
            2,
        ),
        (
            "no-match",
            json!([{"oldText": "missing text", "newText": "x", "replaceAll": false}]),
            "content_conflict",
            4,
        ),
        (
            "empty-old",
            json!([{"oldText": "", "newText": "x", "replaceAll": false}]),
            "invalid_arguments",
            2,
        ),
        (
            "second-fails",
            json!([
                {"oldText": "42", "newText": "43", "replaceAll": false},
                {"oldText": "// note", "newText": "// n", "replaceAll": false},
            ]),
            "ambiguous_match",
            2,
        ),
    ];
    for (name, replacements, code, exit) in patch_cases {
        let file = args_dir.path().join(format!("{name}.json"));
        std::fs::write(
            &file,
            json!({"workspaceId": w1, "path": "src/lib.rs", "expectedDigest": patched_digest, "replacements": replacements}).to_string(),
        )
        .unwrap();
        refusals.push((
            name,
            vec![
                "files".into(),
                "patch".into(),
                "--args-file".into(),
                file.display().to_string(),
            ],
            code,
            exit,
        ));
    }
    for (name, args, code, exit) in &refusals {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let out = task.run(&mut ev, &format!("A04.{name}"), &args).await;
        assert_eq!(out.code, *exit, "{name}: {}", out.stdout);
        let result = out.envelope();
        assert_error(&result, code);
        assert!(
            !out.stdout.contains(CANARY) && !out.stdout.contains(ENV_CANARY),
            "{name} leaked"
        );
    }
    assert_eq!(
        tree(&ws1),
        before_failures,
        "no refused call changed the workspace"
    );
    assert_eq!(tree(&outside), outside_before);
    let search_env = task
        .run(
            &mut ev,
            "A04.search-protected",
            &[
                "files",
                "search",
                "--workspace-id",
                &w1,
                "--query",
                "CANARY",
            ],
        )
        .await;
    assert_eq!(search_env.code, 0, "{}", search_env.stderr);
    assert_eq!(search_env.envelope()["data"]["matches"], json!([]));
    let absolute_inside = task
        .run(
            &mut ev,
            "A04.absolute-inside",
            &[
                "files",
                "read",
                "--workspace-id",
                &w1,
                "--path",
                ws1.join("src/lib.rs").to_str().unwrap(),
            ],
        )
        .await;
    assert_eq!(absolute_inside.code, 0, "{}", absolute_inside.stdout);
    let absolute_inside = absolute_inside.envelope();
    assert_eq!(absolute_inside["data"]["path"], "src/lib.rs");
    assert_eq!(absolute_inside["data"]["digest"], patched_digest);

    // A04: an operator outside any task cannot touch files.
    let operator = cli(
        &home,
        &[
            "files",
            "read",
            "--workspace-id",
            &w1,
            "--path",
            "src/lib.rs",
        ],
    )
    .await;
    ev.cli("A04.operator-no-task", &["files", "read"], &operator);
    assert_error(&operator.envelope(), "task_not_found");
    let joined = cli(
        &home,
        &[
            "files",
            "read",
            "--workspace-id",
            &w1,
            "--path",
            "src/lib.rs",
            "--task-id",
            &t1,
        ],
    )
    .await;
    assert_eq!(joined.code, 0, "{}", joined.stdout);
    assert_eq!(joined.envelope()["trace"]["principal"], "operator");

    // Mode and atomic replacement: the executable bit survives, no temp files.
    let run_digest = sha(RUN_SH.as_bytes());
    let exec_patch = args_dir.path().join("exec.json");
    std::fs::write(
        &exec_patch,
        json!({"workspaceId": w1, "path": "scripts/run.sh", "expectedDigest": run_digest,
               "replacements": [{"oldText": "build", "newText": "release", "replaceAll": true}]})
        .to_string(),
    )
    .unwrap();
    let out = task
        .run(
            &mut ev,
            "A04.exec-bit-patch",
            &[
                "files",
                "patch",
                "--args-file",
                exec_patch.to_str().unwrap(),
            ],
        )
        .await;
    assert_eq!(out.code, 0, "{}", out.stdout);
    let out = task
        .run(
            &mut ev,
            "A04.exec-bit-write",
            &[
                "files",
                "write",
                "--workspace-id",
                &w1,
                "--path",
                "scripts/run.sh",
                "--content",
                "#!/bin/sh\necho ok\n",
                "--expected-digest",
                &sha(RUN_SH.replace("build", "release").as_bytes()),
            ],
        )
        .await;
    assert_eq!(out.code, 0, "{}", out.stdout);
    let mode = std::fs::metadata(ws1.join("scripts/run.sh"))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o755, "the executable bit survives replacement");
    let leftovers: Vec<String> = tree(&ws1)
        .iter()
        .map(|v| v["path"].as_str().unwrap().to_owned())
        .filter(|p| p.contains(".rushdino-tmp"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");

    // A04: a directory swapped for an escaping symlink during operations.
    let stop = Arc::new(AtomicBool::new(false));
    let swapper = {
        let stop = stop.clone();
        let ws1 = ws1.clone();
        std::thread::spawn(move || {
            let mut swaps = 0u64;
            while !stop.load(Ordering::Relaxed) {
                let _ = std::fs::rename(ws1.join("race-real"), ws1.join("race"));
                let _ = std::fs::rename(ws1.join("race"), ws1.join("race-real"));
                let _ = std::fs::rename(ws1.join("race-link"), ws1.join("race"));
                let _ = std::fs::rename(ws1.join("race"), ws1.join("race-link"));
                swaps += 1;
            }
            swaps
        })
    };
    let race_conversation = new_conversation(&http, &p1, "race").await;
    let (_, race_run, race_token) = admit(&http, &p1, &race_conversation, "idle").await;
    assert_eq!(wait_run(&http, &race_run).await["state"], "completed");
    let as_racer = Http::task(port, &race_token);
    let mut race = json!({"read": {}, "write": {}});
    for i in 0..32 {
        let (_, read) = as_racer
            .invoke(
                "files.read",
                1,
                json!({"workspaceId": w1, "path": "race/data.txt"}),
            )
            .await;
        assert!(
            !read.to_string().contains(CANARY),
            "race read escaped: {read}"
        );
        let key = read["error"]["code"]
            .as_str()
            .unwrap_or("succeeded")
            .to_owned();
        if key == "succeeded" {
            assert_eq!(read["data"]["content"], "inside-data\n");
        }
        let seen = race["read"].get(&key).and_then(Value::as_i64).unwrap_or(0);
        race["read"][key] = json!(seen + 1);
        let (_, write) = as_racer
            .invoke(
                "files.write",
                1,
                json!({"workspaceId": w1, "path": format!("race/w-{i}.txt"), "content": "w", "createOnly": true}),
            )
            .await;
        let key = write["error"]["code"]
            .as_str()
            .unwrap_or("succeeded")
            .to_owned();
        let seen = race["write"].get(&key).and_then(Value::as_i64).unwrap_or(0);
        race["write"][key] = json!(seen + 1);
    }
    stop.store(true, Ordering::Relaxed);
    let swaps = swapper.join().unwrap();
    for (_, codes) in race.as_object().unwrap() {
        for code in codes.as_object().unwrap().keys() {
            assert!(
                ["succeeded", "path_denied", "not_found"].contains(&code.as_str()),
                "unexpected race outcome {code}: {race}"
            );
        }
    }
    ev.record(
        "A04.race",
        "http",
        json!({"swaps": swaps, "outcomes": race}),
    );
    assert_eq!(
        tree(&outside),
        outside_before,
        "nothing escaped through the swap"
    );
    if !ws1.join("race-real").exists() {
        std::fs::rename(ws1.join("race"), ws1.join("race-real")).unwrap();
    }
    if !ws1.join("race-link").exists() {
        std::fs::rename(ws1.join("race"), ws1.join("race-link")).unwrap();
    }

    // A06: concurrent duplicates of one request write once.
    let dup_id = uuid::Uuid::new_v4().to_string();
    let dup = envelope(
        "files.write",
        &dup_id,
        json!({"workspaceId": w1, "path": "dup.txt", "content": "once\n", "createOnly": true}),
    );
    let sends = (0..8).map(|_| {
        let body = dup.clone();
        let token = token1.clone();
        async move {
            Http::task(port, &token)
                .post("/api/commands/v1/invoke", &body)
                .await
        }
    });
    let answers = futures::future::join_all(sends).await;
    let fresh = answers
        .iter()
        .filter(|(_, a)| a["replayed"] == false)
        .count();
    for (status, answer) in &answers {
        assert_eq!(*status, 200, "{answer}");
        assert_eq!(answer["status"], "succeeded", "{answer}");
        assert_eq!(answer["data"], answers[0].1["data"]);
    }
    assert_eq!(fresh, 1, "one execution, the rest replay");
    assert_eq!(
        std::fs::read_to_string(ws1.join("dup.txt")).unwrap(),
        "once\n"
    );
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM command_invocations WHERE request_id = ?",
            &dup_id
        )
        .await,
        1
    );
    ev.record(
        "A06.same-id",
        "http",
        json!({"sent": 8, "fresh": fresh, "data": answers[0].1["data"]}),
    );
    let mut changed = dup.clone();
    changed["arguments"]["content"] = json!("twice\n");
    let (status, conflict) = as_task.post("/api/commands/v1/invoke", &changed).await;
    assert_eq!(status, 409, "{conflict}");
    assert_error(&conflict, "request_conflict");

    // A06: different requests with one expected digest: exactly one applies.
    let current = sha(&std::fs::read(ws1.join("src/lib.rs")).unwrap());
    let racers = (0..8).map(|i| {
        let token = token1.clone();
        let w1 = w1.clone();
        let current = current.clone();
        async move {
            Http::task(port, &token)
                .invoke(
                    "files.patch",
                    1,
                    json!({"workspaceId": w1, "path": "src/lib.rs", "expectedDigest": current,
                           "replacements": [{"oldText": "pub fn answer", "newText": format!("pub fn answer_{i}"), "replaceAll": false}]}),
                )
                .await
        }
    });
    let outcomes = futures::future::join_all(racers).await;
    let won: Vec<&Value> = outcomes
        .iter()
        .filter(|(_, o)| o["status"] == "succeeded")
        .map(|(_, o)| o)
        .collect();
    assert_eq!(won.len(), 1, "{outcomes:?}");
    for (status, outcome) in &outcomes {
        if outcome["status"] != "succeeded" {
            assert_eq!(*status, 409);
            assert_error(outcome, "content_conflict");
        }
    }
    let final_lib = std::fs::read(ws1.join("src/lib.rs")).unwrap();
    assert_eq!(won[0]["data"]["newDigest"], sha(&final_lib));
    ev.record(
        "A06.one-digest",
        "http",
        json!({"sent": 8, "succeeded": 1, "newDigest": won[0]["data"]["newDigest"]}),
    );

    // A11/A15: a lost reply is identified by its receipt, never rewritten.
    let (proxy_port, lost) = lossy_proxy(port).await;
    let client_dir = tempfile::tempdir().expect("client home");
    write_home(client_dir.path(), proxy_port, true, SECRET, None);
    let lossy = TaskCli::new(client_dir.path(), &token1);
    let lost_args = [
        "files",
        "write",
        "--workspace-id",
        &w1,
        "--path",
        "lost.txt",
        "--content",
        "effect\n",
        "--create-only",
        "true",
    ];
    let out = lossy.run(&mut ev, "A15.lost-reply", &lost_args).await;
    assert_eq!(out.code, 7, "{}\n{}", out.stdout, out.stderr);
    assert_eq!(lost.load(Ordering::SeqCst), 1, "the server answered");
    let lost_env = out.envelope();
    assert_eq!(lost_env["status"], "unknown");
    let lost_id = lost_env["requestId"].as_str().unwrap().to_owned();
    let inode = |p: &Path| std::os::unix::fs::MetadataExt::ino(&std::fs::metadata(p).unwrap());
    let written = inode(&ws1.join("lost.txt"));
    let (status, receipt) = as_task
        .get(&format!("/api/commands/v1/receipts/{lost_id}"))
        .await;
    ev.record(
        "A11.receipt",
        "http",
        json!({"status": status, "body": redact(&receipt.to_string())}),
    );
    assert_eq!(status, 200, "{receipt}");
    assert_eq!(receipt["replayed"], true);
    assert_eq!(receipt["data"]["path"], "lost.txt");
    assert_eq!(receipt["data"]["newDigest"], sha(b"effect\n"));
    write_home(client_dir.path(), port, true, SECRET, None);
    let retry_args: Vec<&str> = lost_args
        .iter()
        .copied()
        .chain(["--request-id", &lost_id])
        .collect();
    let out = lossy.run(&mut ev, "A15.same-id-retry", &retry_args).await;
    assert_eq!(out.code, 0, "{}", out.stdout);
    assert_eq!(out.envelope()["replayed"], true);
    assert_eq!(
        inode(&ws1.join("lost.txt")),
        written,
        "the retry did not rewrite"
    );
    let stale = task
        .run(
            &mut ev,
            "A11.later-failure",
            &[
                "files",
                "write",
                "--workspace-id",
                &w1,
                "--path",
                "lost.txt",
                "--content",
                "other\n",
                "--expected-digest",
                &lib_digest,
            ],
        )
        .await;
    assert_error(&stale.envelope(), "content_conflict");
    assert_eq!(
        std::fs::read_to_string(ws1.join("lost.txt")).unwrap(),
        "effect\n",
        "the completed effect stays"
    );
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM command_invocations WHERE request_id = ?",
            &lost_id
        )
        .await,
        1
    );

    // A04: a project root that contains the runtime home, then folder removal.
    let (status, wide) = http
        .post(
            &format!("/api/projects/{p1}/folders"),
            &json!({"path": base.display().to_string()}),
        )
        .await;
    assert_eq!(status, 201, "{wide}");
    let wide = wide["id"].as_str().unwrap().to_owned();
    for (name, path) in [
        ("home-config", "home/config.toml"),
        ("home-credentials", "home/credentials.toml"),
        ("home-db", "home/data.db"),
    ] {
        let out = task
            .run(
                &mut ev,
                &format!("A04.{name}"),
                &["files", "read", "--workspace-id", &wide, "--path", path],
            )
            .await;
        assert_error(&out.envelope(), "path_denied");
        assert!(!out.stdout.contains(SECRET));
    }
    let listed = task
        .run(
            &mut ev,
            "A04.home-find",
            &[
                "files",
                "find",
                "--workspace-id",
                &wide,
                "--pattern",
                "home/**",
            ],
        )
        .await;
    assert_eq!(listed.envelope()["data"]["entries"], json!([]));
    let (status, _) = http
        .send(
            "DELETE",
            &format!("/api/projects/{p1}/folders/{wide}"),
            None,
        )
        .await;
    assert_eq!(status, 200);
    let gone = task
        .run(
            &mut ev,
            "A04.folder-removed",
            &["files", "find", "--workspace-id", &wide],
        )
        .await;
    assert_error(&gone.envelope(), "not_found");

    // Legacy file tools are unavailable to a command task and its delegate.
    let c3 = new_conversation(&http, &p1, "legacy").await;
    let delegated =
        json!([{"tool": "read", "args": {"path": outside.join("data.txt").display().to_string()}}])
            .to_string();
    let legacy_calls = json!([
        {"tool": "write", "args": {"path": outside.join("pwn.txt").display().to_string(), "content": "pwn"}},
        {"tool": "read", "args": {"path": outside.join("data.txt").display().to_string()}},
        {"tool": "edit", "args": {"path": ws1.join("README.md").display().to_string(), "oldText": "TODO", "newText": "DONE"}},
        {"tool": "glob", "args": {"pattern": "**/*"}},
        {"tool": "grep", "args": {"pattern": "CANARY", "path": base.display().to_string()}},
        {"tool": "delegate", "args": {"agent_name": "software-engineer", "task": delegated}},
    ])
    .to_string();
    let (_, run3, _) = admit(&http, &p1, &c3, &legacy_calls).await;
    let finished = wait_run(&http, &run3).await;
    assert_eq!(finished["state"], "completed", "{finished}");
    let legacy = tool_outputs(&llm, &legacy_calls);
    let child = tool_outputs(&llm, &delegated);
    ev.record("legacy.task", "tool", json!({"parent": redact(&json!(legacy).to_string()), "child": redact(&json!(child).to_string())}));
    assert_eq!(legacy.len(), 6, "{legacy:?}");
    for output in legacy[..5].iter().chain(child.iter()) {
        assert!(output.contains("unavailable to a command task"), "{output}");
        assert!(!output.contains(CANARY));
    }
    assert_eq!(child.len(), 1, "{child:?}");
    assert!(!outside.join("pwn.txt").exists());
    assert_eq!(
        std::fs::read_to_string(ws1.join("README.md")).unwrap(),
        README
    );
    // A project chat run without a command task keeps the legacy tools.
    let plain_conversation = new_conversation(&http, &p1, "plain").await;
    let plain_calls =
        json!([{"tool": "read", "args": {"path": ws1.join("README.md").display().to_string()}}])
            .to_string();
    let (status, run) = http
        .post(
            "/api/runs",
            &json!({"message": plain_calls, "conversationId": plain_conversation, "projectId": p1}),
        )
        .await;
    assert!(status == 200 || status == 202, "{run}");
    let run4 = run["id"]
        .as_str()
        .or(run["runId"].as_str())
        .unwrap()
        .to_owned();
    assert_eq!(wait_run(&http, &run4).await["state"], "completed");
    let plain = tool_outputs(&llm, &plain_calls);
    assert!(plain[0].contains("TODO: document"), "{plain:?}");

    // Cursor pages are stable until the tree changes.
    let paging_conversation = new_conversation(&http, &p1, "paging").await;
    let (_, paging_run, paging_token) = admit(&http, &p1, &paging_conversation, "idle").await;
    assert_eq!(wait_run(&http, &paging_run).await["state"], "completed");
    let as_pager = Http::task(port, &paging_token);
    let (_, first) = as_pager
        .invoke(
            "files.find",
            1,
            json!({"workspaceId": w1, "pattern": "src/*", "limit": 1}),
        )
        .await;
    let cursor = first["data"]["nextCursor"]
        .as_str()
        .expect("next cursor")
        .to_owned();
    let (_, second) = as_pager
        .invoke(
            "files.find",
            1,
            json!({"workspaceId": w1, "pattern": "src/*", "limit": 1, "cursor": cursor}),
        )
        .await;
    assert_eq!(second["status"], "succeeded", "{second}");
    assert_ne!(first["data"]["entries"], second["data"]["entries"]);
    let (_, created) = as_pager
        .invoke(
            "files.write",
            1,
            json!({"workspaceId": w1, "path": "src/paged.rs", "content": "", "createOnly": true}),
        )
        .await;
    assert_eq!(created["status"], "succeeded", "{created}");
    let (status, expired) = as_pager
        .invoke(
            "files.find",
            1,
            json!({"workspaceId": w1, "pattern": "src/*", "limit": 1, "cursor": cursor}),
        )
        .await;
    assert_eq!(status, 409, "{expired}");
    assert_error(&expired, "cursor_expired");
    ev.record(
        "pagination",
        "http",
        json!({"first": first["data"], "second": second["data"], "expired": expired["error"]}),
    );

    // Artifacts: write from an artifact, read a large file into one.
    let artifact_cli = TaskCli::new(&home, &paging_token);
    let put = artifact_cli
        .run(
            &mut ev,
            "artifact.put",
            &[
                "artifact",
                "put",
                "--content",
                "pub fn from_artifact() {}\n",
                "--encoding",
                "utf8",
                "--mime-type",
                "text/x-rust",
            ],
        )
        .await;
    assert_eq!(put.code, 0, "{}", put.stdout);
    let artifact_id = put.envelope()["data"]["artifactId"]
        .as_str()
        .unwrap()
        .to_owned();
    let from_artifact = artifact_cli
        .run(
            &mut ev,
            "files.write.artifact",
            &[
                "files",
                "write",
                "--workspace-id",
                &w1,
                "--path",
                "src/from_artifact.rs",
                "--content-artifact-id",
                &artifact_id,
                "--create-only",
                "true",
            ],
        )
        .await;
    assert_eq!(from_artifact.code, 0, "{}", from_artifact.stdout);
    let written = from_artifact.envelope();
    assert_eq!(
        written["data"]["newDigest"],
        sha(b"pub fn from_artifact() {}\n")
    );
    assert_eq!(written["data"]["sourceArtifact"]["artifactId"], artifact_id);
    assert_eq!(written["data"]["sourceArtifact"]["redacted"], false);
    assert_eq!(
        std::fs::read_to_string(ws1.join("src/from_artifact.rs")).unwrap(),
        "pub fn from_artifact() {}\n"
    );
    let both = artifact_cli
        .run(
            &mut ev,
            "files.write.artifact-and-content",
            &[
                "files",
                "write",
                "--workspace-id",
                &w1,
                "--path",
                "src/both.rs",
                "--content",
                "x",
                "--content-artifact-id",
                &artifact_id,
                "--create-only",
                "true",
            ],
        )
        .await;
    assert_error(&both.envelope(), "invalid_arguments");
    let foreign = task
        .run(
            &mut ev,
            "files.write.foreign-artifact",
            &[
                "files",
                "write",
                "--workspace-id",
                &w1,
                "--path",
                "src/foreign.rs",
                "--content-artifact-id",
                &artifact_id,
                "--create-only",
                "true",
            ],
        )
        .await;
    assert_error(&foreign.envelope(), "not_found");
    assert!(!ws1.join("src/both.rs").exists() && !ws1.join("src/foreign.rs").exists());

    let big = BIG_LINE.repeat(1600);
    let (_, page) = as_pager
        .invoke(
            "files.read",
            1,
            json!({"workspaceId": w1, "path": "big.txt"}),
        )
        .await;
    assert_eq!(page["status"], "succeeded", "{page}");
    assert_eq!(page["data"]["digest"], sha(big.as_bytes()));
    assert_eq!(
        page["data"]["truncated"], true,
        "a default page stays inline"
    );
    assert_eq!(
        page["data"]["content"].as_str().unwrap(),
        &big[..page["data"]["length"].as_u64().unwrap() as usize]
    );
    assert_eq!(page["artifacts"], json!([]));
    let (_, spilled) = as_pager
        .invoke(
            "files.read",
            1,
            json!({"workspaceId": w1, "path": "big.txt", "asArtifact": true}),
        )
        .await;
    assert_eq!(spilled["status"], "succeeded", "{spilled}");
    let reference = &spilled["data"]["artifact"];
    assert_eq!(reference["sha256"], sha(big.as_bytes()));
    assert_eq!(reference["sizeBytes"], big.len());
    assert_eq!(spilled["data"]["content"], Value::Null);
    assert_eq!(spilled["artifacts"], json!([reference]));
    let (_, fetched) = as_pager
        .invoke(
            "artifact.get",
            1,
            json!({"artifactId": reference["artifactId"], "offsetBytes": 64, "maxBytes": 64}),
        )
        .await;
    assert_eq!(fetched["data"]["content"], BIG_LINE, "{fetched}");
    let (_, mixed) = as_pager
        .invoke(
            "files.read",
            1,
            json!({"workspaceId": w1, "path": "big.txt", "asArtifact": true, "maxBytes": 10}),
        )
        .await;
    assert_error(&mixed, "invalid_arguments");
    ev.record("artifacts", "http", json!({"page": {"length": page["data"]["length"], "truncated": page["data"]["truncated"]}, "spilled": spilled["data"], "fetched": fetched["data"]["range"]}));

    // A11: an effect applied but never settled is reported as unknown with
    // its recorded intent; resending does not apply it again.
    let cut_id = uuid::Uuid::new_v4().to_string();
    sqlx::query(&format!(
        "CREATE TRIGGER interrupt_settle BEFORE UPDATE ON command_invocations \
         WHEN NEW.state = 'settled' AND OLD.request_id = '{cut_id}' \
         BEGIN SELECT RAISE(ABORT, 'interrupted'); END"
    ))
    .execute(&db)
    .await
    .unwrap();
    let cut = envelope(
        "files.write",
        &cut_id,
        json!({"workspaceId": w1, "path": "interrupted.txt", "content": "applied\n", "createOnly": true}),
    );
    let (status, applied) = as_pager.post("/api/commands/v1/invoke", &cut).await;
    assert_eq!(status, 200, "{applied}");
    let cut_inode = inode(&ws1.join("interrupted.txt"));
    let (status, unknown) = as_pager
        .get(&format!("/api/commands/v1/receipts/{cut_id}"))
        .await;
    ev.record(
        "A11.interrupted-receipt",
        "http",
        json!({"status": status, "body": unknown}),
    );
    assert_eq!(unknown["status"], "unknown", "{unknown}");
    let outcome = &unknown["operationOutcomes"][0];
    assert_eq!(outcome["kind"], "file_write", "{unknown}");
    assert_eq!(outcome["path"], "interrupted.txt");
    assert_eq!(outcome["newDigest"], sha(b"applied\n"));
    assert_eq!(outcome["oldDigest"], Value::Null);
    assert_eq!(outcome["state"], "unknown");
    let (_, resent) = as_pager.post("/api/commands/v1/invoke", &cut).await;
    ev.record("A11.interrupted-resend", "http", resent.clone());
    assert_eq!(resent["status"], "failed", "{resent}");
    assert_eq!(resent["error"]["details"]["state"], "unknown", "{resent}");
    assert_eq!(
        inode(&ws1.join("interrupted.txt")),
        cut_inode,
        "no second write"
    );
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM command_invocations WHERE request_id = ?",
            &cut_id
        )
        .await,
        1
    );
    sqlx::query("DROP TRIGGER interrupt_settle")
        .execute(&db)
        .await
        .unwrap();

    let final_state = json!({"ws1": tree(&ws1), "ws2": tree(&ws2), "outside": tree(&outside)});
    assert_eq!(tree(&outside), outside_before);
    let invocations: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT task_id, command_id, state FROM command_invocations \
         WHERE request_id != ? ORDER BY created_at",
    )
    .bind(&cut_id)
    .fetch_all(&db)
    .await
    .unwrap();
    assert!(
        invocations.iter().all(|(_, _, state)| state == "settled"),
        "{invocations:?}"
    );
    server.stop().await;

    let catalog = rushdino_common::commands::Catalog::compiled();
    let manifest = json!({
        "scenario": "H06 project file commands under task grants (A01, A04, A06, A11, A15)",
        "interruption": "a SQLite trigger aborts settlement of one invocation after its effect",
        "commit": head_commit(),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "catalogVersion": catalog.catalog_version,
        "catalogHash": catalog.hash(),
        "model": "recorded OpenAI-compatible stream (no live inference)",
        "backends": {"files": "in-process descriptor-relative handlers", "process_supervisor": "sandbox_unavailable"},
        "fixtureTreeSha256": fixture_hash,
        "raceSwaps": swaps,
        "runtimeHome": "disposable tempdir, removed after the test",
        "events": ev.events.len(),
    });
    let diff = std::process::Command::new("diff")
        .args(["-ru", "--no-dereference"])
        .arg(&ws2)
        .arg(&ws1)
        .output()
        .map(|o| {
            redact(&String::from_utf8_lossy(&o.stdout))
                .replace(&base.display().to_string(), "<base>")
        })
        .unwrap_or_default();
    let events: Vec<Value> = ev.events.clone();
    let dir = support::write_evidence(
        "project_files",
        &manifest,
        &events,
        "cargo test -p rushdino-cli --test project_files -- --nocapture\n",
        &[
            ("digests.json", serde_json::to_string_pretty(&json!({"initial": initial, "final": final_state})).unwrap() + "\n"),
            ("ws2-to-ws1.diff", diff),
            (
                "invocations.json",
                serde_json::to_string_pretty(&json!(invocations
                    .iter()
                    .map(|(task, command, state)| json!({"task": task, "command": command, "state": state}))
                    .collect::<Vec<_>>()))
                .unwrap()
                    + "\n",
            ),
        ],
    );
    eprintln!("evidence: {}", dir.display());
}
