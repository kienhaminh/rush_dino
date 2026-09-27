//! H11: inspect and isolate a dirty coding workspace (A12 part, A01 status arm).
//! Production `build_app_with_state`, real migrations and listeners, the real
//! `rushdino` binary, HMAC and task credentials, a recorded LLM at the HTTP
//! seam and a real Git fixture with operator hooks, filters and config.
//! Evidence goes to `$CARGO_TARGET_TMPDIR/workspace_snapshots/`.
//!
//! Failure modes this guards:
//! - status, diff or isolate write to the source checkout or its `.git`
//!   (index, refs, worktree metadata), including a linked worktree's common dir;
//! - operator Git hooks, `core.fsmonitor` or a `filter.*.clean` driver run
//!   with server authority while inspecting or isolating;
//! - repository config (`core.worktree`, remote URLs with tokens) widens what
//!   is listed or appears in results or artifacts; a folder without its own
//!   `.git` is inspected through a parent repository;
//! - a supported dirty change (modify, add, delete, binary) is dropped,
//!   altered or redacted in the isolated copy, or an unselected one leaks in;
//! - a mode-only change, symlink or oversize file is silently omitted instead
//!   of an explicit `unsupported_snapshot`, or a refused isolate leaves a
//!   directory or database row behind;
//! - a tracked protected file (`.env.example`) vanishes without being listed;
//! - the isolated workspace carries `.git`, links or ignored build output, or
//!   a link planted in it reaches the runtime home above it;
//! - the base manifest does not match the isolated bytes or can change;
//! - another task reaches an isolated workspace; a replayed isolate creates
//!   a second one;
//! - status or diff are unbounded, read through links, omit binary digests,
//!   or disagree between CLI and the agent `command` tool;
//! - credentials or canaries appear in evidence.
mod support;

use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
};

use axum::{extract::State, routing::post, Json, Router};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use support::{
    assert_error, cli_env, free_port, head_commit, serve, start_server, write_home, Evidence, Http,
};

const SECRET: &str = "workspace-snapshots-operator-secret-7e1a";
const CANARY: &str = "OUTSIDE-CANARY-4c2d";
const ENV_CANARY: &str = "ENV-CANARY-b83f";
const GITCFG_CANARY: &str = "GITCFG-CANARY-0d9e";
const VOLATILE: [&str; 3] = ["requestId", "invocationId", "trace"];
const LIB: &str = "pub fn answer() -> u32 {\n    41\n}\n";
const LIB_DIRTY: &str = "pub fn answer() -> u32 {\n    42\n}\n";
const LIB_AGENT: &str = "pub fn answer() -> u32 {\n    43\n}\n";
const LIB_USER: &str = "pub fn answer() -> u32 {\n    44\n}\n";
const MAIN: &str = "fn main() {}\n";
const NEW: &str = "pub fn new() {}\n";
const README: &str = "# Fixture\n";
const RUN_SH: &str = "#!/bin/sh\necho build\n";
const MAX_FILE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Default)]
struct Llm {
    requests: Arc<Mutex<Vec<Value>>>,
}

/// Replays the JSON call list on the `Objective:` line as `command` calls.
async fn recorded_llm(State(llm): State<Llm>, Json(body): Json<Value>) -> String {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    llm.requests.lock().unwrap().push(body);
    let user = messages
        .iter()
        .rposition(|m| m["role"] == "user")
        .unwrap_or(0);
    let content = messages[user]["content"].as_str().unwrap_or_default();
    let objective = content
        .lines()
        .find_map(|line| line.strip_prefix("Objective: "))
        .unwrap_or(content);
    let calls: Vec<Value> = serde_json::from_str(objective).unwrap_or_default();
    let done = messages[user..]
        .iter()
        .filter(|m| m["role"] == "tool")
        .count();
    let usage = json!({"prompt_tokens": 40, "completion_tokens": 2, "total_tokens": 42});
    let chunk = match calls.get(done) {
        Some(call) => json!({"choices": [{"index": 0, "delta": {"tool_calls": [{
            "index": 0,
            "id": format!("call_{}", uuid::Uuid::new_v4().simple()),
            "type": "function",
            "function": {"name": "command", "arguments": call.to_string()},
        }]}, "finish_reason": "tool_calls"}], "usage": usage}),
        None => {
            json!({"choices": [{"index": 0, "delta": {"content": "done"}, "finish_reason": "stop"}], "usage": usage})
        }
    };
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

fn tool_outputs(llm: &Llm, marker: &str) -> Vec<Value> {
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
        .map(|m| {
            serde_json::from_str(m["content"].as_str().unwrap_or_default()).expect("tool envelope")
        })
        .collect()
}

fn redact(text: &str, base: &Path) -> String {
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
        .replace(GITCFG_CANARY, "<gitcfg-canary>")
        .replace(&base.display().to_string(), "<base>")
}

fn sha(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn binary(seed: u8) -> Vec<u8> {
    (0..1024u32)
        .map(|i| (i as u8).wrapping_mul(7).wrapping_add(seed))
        .chain([0u8, 0, 255])
        .collect()
}

/// Relative path -> content digest, mode or link target for everything under
/// `root`, `.git` included, following nothing.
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

fn files_of(tree: &[Value]) -> Vec<(String, String, String)> {
    tree.iter()
        .filter(|v| v["sha256"].is_string())
        .map(|v| {
            (
                v["path"].as_str().unwrap().to_owned(),
                v["sha256"].as_str().unwrap().to_owned(),
                v["mode"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

/// The test's own Git, isolated from the operator's config, hooks and any
/// `GIT_*` variables inherited from a surrounding Git hook.
fn git(dir: &Path, home: &Path, args: &[&str]) -> String {
    let mut command = Command::new("git");
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("GIT_") {
            command.env_remove(key);
        }
    }
    let output = command
        .current_dir(dir)
        .env("HOME", home)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .output()
        .expect("run git");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn write_mode(path: &Path, bytes: &[u8], mode: u32) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// A committed repository, a linked worktree of it, then operator hooks,
/// filters and config that must never run or leak, then dirty changes.
fn seed_repo(
    repo: &Path,
    linked: &Path,
    outside: &Path,
    markers: &Path,
    git_home: &Path,
) -> String {
    write_mode(&repo.join("src/lib.rs"), LIB.as_bytes(), 0o644);
    write_mode(&repo.join("src/main.rs"), MAIN.as_bytes(), 0o644);
    write_mode(&repo.join("README.md"), README.as_bytes(), 0o644);
    write_mode(&repo.join("assets/logo.bin"), &binary(1), 0o644);
    write_mode(&repo.join("scripts/run.sh"), RUN_SH.as_bytes(), 0o755);
    write_mode(&repo.join(".env.example"), b"EXAMPLE=1\n", 0o644);
    write_mode(&repo.join(".gitignore"), b"target/\n.env\n", 0o644);
    write_mode(&repo.join(".gitattributes"), b"* filter=canary\n", 0o644);
    git(repo, git_home, &["init", "-q"]);
    git(repo, git_home, &["add", "-A"]);
    git(repo, git_home, &["commit", "-q", "-m", "fixture"]);
    git(
        repo,
        git_home,
        &[
            "worktree",
            "add",
            "-q",
            linked.to_str().unwrap(),
            "-b",
            "linked",
        ],
    );
    let head = git(repo, git_home, &["rev-parse", "HEAD"]);

    let canary = |name: &str| {
        let script = markers.join(format!("{name}.sh"));
        write_mode(
            &script,
            format!(
                "#!/bin/sh\ntouch '{}'\ncat\n",
                markers.join(format!("{name}.ran")).display()
            )
            .as_bytes(),
            0o755,
        );
        script.display().to_string()
    };
    for hook in [
        "post-checkout",
        "post-index-change",
        "reference-transaction",
        "pre-commit",
        "pre-auto-gc",
    ] {
        write_mode(
            &repo.join(".git/hooks").join(hook),
            std::fs::read(canary(hook)).unwrap().as_slice(),
            0o755,
        );
    }
    let config = format!(
        "[core]\n\tfsmonitor = {}\n\tworktree = {}\n[filter \"canary\"]\n\tclean = {}\n\tsmudge = {}\n\trequired = true\n\
         [remote \"origin\"]\n\turl = https://fixture:{GITCFG_CANARY}@example.invalid/repo.git\n",
        canary("fsmonitor"),
        outside.display(),
        canary("clean"),
        canary("smudge"),
    );
    let mut existing = std::fs::read_to_string(repo.join(".git/config")).unwrap();
    existing.push_str(&config);
    std::fs::write(repo.join(".git/config"), existing).unwrap();

    write_mode(&repo.join("src/lib.rs"), LIB_DIRTY.as_bytes(), 0o644);
    write_mode(&repo.join("src/new.rs"), NEW.as_bytes(), 0o644);
    std::fs::remove_file(repo.join("README.md")).unwrap();
    write_mode(&repo.join("assets/logo.bin"), &binary(2), 0o644);
    std::fs::set_permissions(
        repo.join("scripts/run.sh"),
        std::fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    std::os::unix::fs::symlink("../outside/secret.txt", repo.join("link-out")).unwrap();
    write_mode(
        &repo.join("big.dat"),
        &vec![b'x'; MAX_FILE_BYTES + 1],
        0o644,
    );
    write_mode(&repo.join("target/out.o"), b"object\n", 0o644);
    write_mode(
        &repo.join(".env"),
        format!("TOKEN={ENV_CANARY}\n").as_bytes(),
        0o644,
    );
    head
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

async fn add_folder(http: &Http, project: &str, path: &Path) -> String {
    let (status, folder) = http
        .post(
            &format!("/api/projects/{project}/folders"),
            &json!({"path": path.display().to_string()}),
        )
        .await;
    assert_eq!(status, 201, "{folder}");
    folder["id"].as_str().unwrap().to_owned()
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

fn envelope(command: &str, request_id: &str, arguments: Value) -> Value {
    json!({
        "protocolVersion": 1,
        "commandId": command,
        "contractVersion": 1,
        "requestId": request_id,
        "arguments": arguments,
    })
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
    base: PathBuf,
    env: Vec<(String, String)>,
    args_dir: tempfile::TempDir,
    _state: tempfile::TempDir,
}

impl TaskCli {
    fn new(home: &Path, base: &Path, token: &str) -> Self {
        let state = tempfile::tempdir().expect("task state");
        Self {
            home: home.to_path_buf(),
            base: base.to_path_buf(),
            env: vec![
                ("RUSHDINO_TASK_TOKEN".to_owned(), token.to_owned()),
                (
                    "RUSHDINO_TASK_STATE_DIR".to_owned(),
                    state.path().display().to_string(),
                ),
            ],
            args_dir: tempfile::tempdir().expect("args dir"),
            _state: state,
        }
    }

    async fn run(&self, ev: &mut Evidence, case: &str, args: &[&str]) -> Value {
        let env: Vec<(&str, &str)> = self
            .env
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let out = cli_env(&self.home, &env, args).await;
        ev.record(
            case,
            "cli",
            json!({
                "args": args
                    .iter()
                    .map(|a| redact(a, &self.base).replace(&self.args_dir.path().display().to_string(), "<args>"))
                    .collect::<Vec<_>>(),
                "exit": out.code,
                "stdout": redact(&out.stdout, &self.base),
                "stderr": redact(&out.stderr, &self.base),
            }),
        );
        out.envelope()
    }

    /// Array arguments go through `--args-file`.
    async fn run_json(
        &self,
        ev: &mut Evidence,
        case: &str,
        words: &[&str],
        arguments: Value,
        extra: &[&str],
    ) -> Value {
        let file = self.args_dir.path().join(format!("{case}.json"));
        std::fs::write(&file, arguments.to_string()).unwrap();
        let file = file.display().to_string();
        let mut args: Vec<&str> = words.to_vec();
        args.extend(["--args-file", file.as_str()]);
        args.extend(extra);
        self.run(ev, case, &args).await
    }
}

fn change<'a>(changes: &'a Value, path: &str) -> &'a Value {
    changes
        .as_array()
        .expect("changes")
        .iter()
        .find(|c| c["path"] == path)
        .unwrap_or_else(|| panic!("no change for {path}: {changes}"))
}

fn paths(items: &Value) -> Vec<String> {
    let mut out: Vec<String> = items
        .as_array()
        .expect("items")
        .iter()
        .map(|c| c["path"].as_str().unwrap().to_owned())
        .collect();
    out.sort();
    out
}

async fn count(db: &SqlitePool, sql: &str) -> i64 {
    sqlx::query_scalar(sql)
        .fetch_one(db)
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"))
}

fn isolated_dirs(home: &Path) -> Vec<String> {
    match std::fs::read_dir(home.join("command-workspaces")) {
        Ok(dir) => {
            let mut names: Vec<String> = dir
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        }
        Err(_) => Vec::new(),
    }
}

fn comparable(result: &Value) -> Value {
    support::stable(result, &VOLATILE)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dirty_workspaces_are_inspected_and_isolated_without_losing_edits() {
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
    let repo = base.join("repo");
    let linked = base.join("linked");
    let plain = base.join("plain");
    let outside = base.join("outside");
    let markers = base.join("markers");
    let git_home = base.join("git-home");
    for dir in [&repo, &outside, &markers, &git_home, &plain] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(outside.join("secret.txt"), format!("{CANARY}\n")).unwrap();
    std::fs::write(outside.join("stray.rs"), format!("// {CANARY}\n")).unwrap();
    std::fs::write(plain.join("notes.txt"), "plain\n").unwrap();
    let head = seed_repo(&repo, &linked, &outside, &markers, &git_home);
    let fixture_hash = sha(json!(tree(&repo)).to_string().as_bytes());
    let repo_before = tree(&repo);
    let linked_before = tree(&linked);
    let outside_before = tree(&outside);

    let port = free_port();
    let config = write_home(&home, port, true, SECRET, Some(&llm_base));
    let server = start_server(&home, config).await;
    let http = Http::new(port, Some(SECRET));
    let db = SqlitePool::connect(&format!("sqlite://{}", home.join("data.db").display()))
        .await
        .expect("observe db");

    let (p1, src, c1) = create_project(&http, "alpha", &repo).await;
    let linked_id = add_folder(&http, &p1, &linked).await;
    let plain_id = add_folder(&http, &p1, &plain).await;
    let (t1, run1, token1) = admit(&http, &p1, &c1, "idle").await;
    assert_eq!(wait_run(&http, &run1).await["state"], "completed");
    let task = TaskCli::new(&home, &base, &token1);
    let as_task = Http::task(port, &token1);

    // Discovery: the workspace scope is executable for the task.
    let listed = task
        .run(
            &mut ev,
            "catalog.workspace",
            &["catalog", "list", "--scope", "workspace"],
        )
        .await;
    let ids: Vec<&str> = listed["data"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        [
            "workspace.status",
            "workspace.diff",
            "workspace.isolate",
            "workspace.integrate"
        ],
        "{listed}"
    );

    // Status of the dirty checkout: Git state, bounded changes with binary
    // digests, unsupported entries explicit, nothing from config or outside.
    let status = task
        .run(
            &mut ev,
            "status.source",
            &["workspace", "status", "--workspace-id", &src],
        )
        .await;
    assert_eq!(status["status"], "succeeded", "{status}");
    let data = &status["data"];
    assert_eq!(data["kind"], "project_folder");
    assert_eq!(data["repository"]["kind"], "git");
    assert_eq!(data["repository"]["headCommit"], head.as_str());
    assert_eq!(data["repository"]["branch"], "main");
    assert_eq!(data["dirty"], true);
    assert_eq!(data["truncated"], false);
    assert_eq!(
        paths(&data["changes"]),
        [
            "README.md",
            "assets/logo.bin",
            "big.dat",
            "link-out",
            "scripts/run.sh",
            "src/lib.rs",
            "src/new.rs"
        ],
        "{data}"
    );
    assert_eq!(data["totalChanges"], 7);
    let lib = change(&data["changes"], "src/lib.rs");
    assert_eq!(lib["change"], "modified");
    assert_eq!(lib["baseDigest"], sha(LIB.as_bytes()));
    assert_eq!(lib["digest"], sha(LIB_DIRTY.as_bytes()));
    assert_eq!(lib["supported"], true);
    let logo = change(&data["changes"], "assets/logo.bin");
    assert_eq!(logo["binary"], true);
    assert_eq!(logo["baseDigest"], sha(&binary(1)));
    assert_eq!(logo["digest"], sha(&binary(2)));
    assert_eq!(logo["size"], binary(2).len());
    assert_eq!(logo["supported"], true);
    assert_eq!(change(&data["changes"], "README.md")["change"], "deleted");
    assert_eq!(change(&data["changes"], "src/new.rs")["change"], "added");
    let run_sh = change(&data["changes"], "scripts/run.sh");
    assert_eq!(run_sh["change"], "mode_changed");
    assert_eq!(run_sh["supported"], false);
    assert_eq!(run_sh["reason"], "mode_change");
    assert_eq!(run_sh["baseMode"], "100755");
    assert_eq!(run_sh["mode"], "100644");
    assert_eq!(change(&data["changes"], "link-out")["reason"], "symlink");
    assert_eq!(change(&data["changes"], "link-out")["digest"], Value::Null);
    assert_eq!(change(&data["changes"], "big.dat")["reason"], "too_large");
    assert_eq!(
        data["excluded"],
        json!([{"path": ".env.example", "reason": "protected_path"}])
    );
    assert!(data["snapshot"]["digest"]
        .as_str()
        .is_some_and(|d| d.len() == 64));

    let bounded = task
        .run(
            &mut ev,
            "status.bounded",
            &[
                "workspace",
                "status",
                "--workspace-id",
                &src,
                "--limit",
                "2",
            ],
        )
        .await;
    assert_eq!(bounded["data"]["changes"].as_array().unwrap().len(), 2);
    assert_eq!(bounded["data"]["truncated"], true);
    assert_eq!(bounded["data"]["totalChanges"], 7);
    assert_eq!(bounded["data"]["snapshot"], data["snapshot"]);

    // A01 status arm: the agent `command` tool sees the same state.
    let tool_calls = json!([
        {"commandId": "workspace.status", "contractVersion": 1, "arguments": {"workspaceId": src}},
    ])
    .to_string();
    let c2 = new_conversation(&http, &p1, "tool").await;
    let (t2, run2, token2) = admit(&http, &p1, &c2, &tool_calls).await;
    assert_eq!(wait_run(&http, &run2).await["state"], "completed");
    let tool_results = tool_outputs(&llm, &tool_calls);
    ev.record(
        "A01.tool.status",
        "tool",
        json!(redact(&json!(tool_results).to_string(), &base)),
    );
    assert_eq!(tool_results.len(), 1);
    assert_eq!(tool_results[0]["trace"]["taskId"], t2);
    assert_eq!(comparable(&tool_results[0]), comparable(&status));

    // Isolating every dirty change fails explicitly on the unsupported ones
    // and leaves nothing behind.
    let refused = task
        .run(
            &mut ev,
            "isolate.unsupported",
            &["workspace", "isolate", "--workspace-id", &src],
        )
        .await;
    assert_error(&refused, "unsupported_snapshot");
    let unsupported = &refused["error"]["details"]["unsupported"];
    assert_eq!(
        paths(unsupported),
        ["big.dat", "link-out", "scripts/run.sh"],
        "{refused}"
    );
    assert_eq!(
        change(unsupported, "scripts/run.sh")["reason"],
        "mode_change"
    );
    assert!(
        isolated_dirs(&home).is_empty(),
        "{:?}",
        isolated_dirs(&home)
    );
    assert_eq!(
        count(&db, "SELECT COUNT(*) FROM command_isolated_workspaces").await,
        0
    );
    assert_eq!(
        count(&db, "SELECT COUNT(*) FROM command_workspace_snapshots").await,
        0
    );

    // Selecting the supported changes isolates them over HEAD.
    let isolate_request = uuid::Uuid::new_v4().to_string();
    let selection = json!({"workspaceId": src, "selectedPaths": ["src", "README.md", "assets"]});
    let isolated = task
        .run_json(
            &mut ev,
            "isolate.selected",
            &["workspace", "isolate"],
            selection.clone(),
            &["--request-id", &isolate_request],
        )
        .await;
    assert_eq!(isolated["status"], "succeeded", "{isolated}");
    let iso = &isolated["data"];
    let iws = iso["workspaceId"].as_str().unwrap().to_owned();
    let snapshot_id = iso["baseSnapshotId"].as_str().unwrap().to_owned();
    assert_ne!(iws, src);
    assert_eq!(iso["sourceWorkspaceId"], src.as_str());
    assert_eq!(iso["headCommit"], head.as_str());
    assert_eq!(
        iso["selected"],
        json!(["README.md", "assets/logo.bin", "src/lib.rs", "src/new.rs"])
    );
    assert_eq!(
        paths(&iso["leftBehind"]),
        ["big.dat", "link-out", "scripts/run.sh"]
    );
    assert_eq!(
        iso["excluded"],
        json!([{"path": ".env.example", "reason": "protected_path"}])
    );
    assert_eq!(isolated_dirs(&home), [iws.clone()]);
    let iws_root = home.join("command-workspaces").join(&iws).join("tree");
    let iws_tree = tree(&iws_root);
    assert_eq!(
        files_of(&iws_tree),
        vec![
            (
                ".gitattributes".into(),
                sha(b"* filter=canary\n"),
                "644".into()
            ),
            (".gitignore".into(), sha(b"target/\n.env\n"), "644".into()),
            ("assets/logo.bin".into(), sha(&binary(2)), "644".into()),
            (
                "scripts/run.sh".into(),
                sha(RUN_SH.as_bytes()),
                "755".into()
            ),
            ("src/lib.rs".into(), sha(LIB_DIRTY.as_bytes()), "644".into()),
            ("src/main.rs".into(), sha(MAIN.as_bytes()), "644".into()),
            ("src/new.rs".into(), sha(NEW.as_bytes()), "644".into()),
        ],
        "{iws_tree:?}"
    );
    assert!(iws_tree.iter().all(|v| v["link"].is_null()));
    assert!(!iws_root.join(".git").exists());
    assert_eq!(iso["entries"], 7);

    // The immutable manifest matches the isolated bytes.
    let manifest_ref = &iso["manifestArtifact"];
    let (_, manifest) = as_task
        .invoke(
            "artifact.get",
            1,
            json!({"artifactId": manifest_ref["artifactId"]}),
        )
        .await;
    assert_eq!(manifest["status"], "succeeded", "{manifest}");
    let manifest: Value =
        serde_json::from_str(manifest["data"]["content"].as_str().unwrap()).expect("manifest json");
    assert_eq!(manifest["snapshotId"], snapshot_id.as_str());
    assert_eq!(iso["manifestSha256"], manifest_ref["sha256"]);
    let listed: Vec<(String, String, String)> = manifest["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["path"].as_str().unwrap().to_owned(),
                e["digest"].as_str().unwrap().to_owned(),
                format!(
                    "{:o}",
                    u32::from_str_radix(e["mode"].as_str().unwrap(), 8).unwrap() & 0o777
                ),
            )
        })
        .collect();
    assert_eq!(listed, files_of(&iws_tree));
    let immutable = sqlx::query("UPDATE command_workspace_snapshots SET manifest = '{}'")
        .execute(&db)
        .await;
    assert!(immutable.is_err(), "snapshot rows are immutable");

    // A same-ID replay returns the same workspace; nothing new is created.
    let replay = task
        .run_json(
            &mut ev,
            "isolate.replay",
            &["workspace", "isolate"],
            selection,
            &["--request-id", &isolate_request],
        )
        .await;
    assert_eq!(replay["replayed"], true, "{replay}");
    assert_eq!(replay["data"]["workspaceId"], iws.as_str());
    assert_eq!(isolated_dirs(&home), [iws.clone()]);
    assert_eq!(
        count(&db, "SELECT COUNT(*) FROM command_isolated_workspaces").await,
        1
    );

    // The source checkout, its .git and outside files are unchanged.
    assert_eq!(tree(&repo), repo_before, "source or .git changed");
    assert_eq!(tree(&outside), outside_before);

    // File commands work inside the isolated workspace and stop at its root.
    let read = task
        .run(
            &mut ev,
            "files.read.isolated",
            &[
                "files",
                "read",
                "--workspace-id",
                &iws,
                "--path",
                "src/lib.rs",
            ],
        )
        .await;
    assert_eq!(read["data"]["content"], LIB_DIRTY);
    std::os::unix::fs::symlink("..", iws_root.join("escape")).unwrap();
    let home_db = home.join("data.db").display().to_string();
    for (case, path) in [
        ("parent", "../manifest.json"),
        ("home", home_db.as_str()),
        ("planted-link", "escape/tree/src/lib.rs"),
        ("git", ".git/config"),
    ] {
        let denied = task
            .run(
                &mut ev,
                &format!("files.read.denied.{case}"),
                &["files", "read", "--workspace-id", &iws, "--path", path],
            )
            .await;
        assert_error(&denied, "path_denied");
    }
    let found = task
        .run(
            &mut ev,
            "files.find.isolated",
            &["files", "find", "--workspace-id", &iws],
        )
        .await;
    assert!(
        found["data"]["entries"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["path"] != "escape" || e["type"] == "symlink"),
        "{found}"
    );
    let patched = task
        .run_json(
            &mut ev,
            "files.patch.isolated",
            &["files", "patch"],
            json!({
                "workspaceId": iws,
                "path": "src/lib.rs",
                "expectedDigest": sha(LIB_DIRTY.as_bytes()),
                "replacements": [{"oldText": "42", "newText": "43", "replaceAll": false}],
            }),
            &[],
        )
        .await;
    assert_eq!(patched["status"], "succeeded", "{patched}");
    let written = task
        .run(
            &mut ev,
            "files.write.isolated-binary",
            &[
                "files",
                "write",
                "--workspace-id",
                &iws,
                "--path",
                "assets/logo.bin",
                "--content",
                &STANDARD.encode(binary(3)),
                "--encoding",
                "base64",
                "--expected-digest",
                &sha(&binary(2)),
            ],
        )
        .await;
    assert_eq!(written["status"], "succeeded", "{written}");

    // Status and diff of the isolated workspace are against its base snapshot.
    let iso_status = task
        .run(
            &mut ev,
            "status.isolated",
            &["workspace", "status", "--workspace-id", &iws],
        )
        .await;
    let data = &iso_status["data"];
    assert_eq!(data["kind"], "isolated", "{iso_status}");
    assert_eq!(data["repository"], Value::Null);
    assert_eq!(data["baseSnapshotId"], snapshot_id.as_str());
    assert_eq!(data["dirty"], true);
    assert_eq!(
        paths(&data["changes"]),
        ["assets/logo.bin", "escape", "src/lib.rs"],
        "{data}"
    );
    assert_eq!(change(&data["changes"], "escape")["reason"], "symlink");
    assert_eq!(
        change(&data["changes"], "src/lib.rs")["baseDigest"],
        sha(LIB_DIRTY.as_bytes())
    );

    let iso_diff = task
        .run(
            &mut ev,
            "diff.isolated",
            &["workspace", "diff", "--workspace-id", &iws],
        )
        .await;
    assert_eq!(iso_diff["status"], "succeeded", "{iso_diff}");
    let data = &iso_diff["data"];
    assert_eq!(data["base"]["kind"], "snapshot");
    assert_eq!(data["base"]["snapshotId"], snapshot_id.as_str());
    let lib = change(&data["files"], "src/lib.rs");
    assert_eq!(lib["baseDigest"], sha(LIB_DIRTY.as_bytes()));
    assert_eq!(lib["currentDigest"], sha(LIB_AGENT.as_bytes()));
    assert_eq!(lib["binary"], false);
    assert_eq!(lib["hunks"], true);
    let logo = change(&data["files"], "assets/logo.bin");
    assert_eq!(logo["binary"], true);
    assert_eq!(logo["hunks"], false);
    assert_eq!(logo["baseDigest"], sha(&binary(2)));
    assert_eq!(logo["currentDigest"], sha(&binary(3)));
    assert_eq!(logo["baseSize"], binary(2).len());
    let (_, diff_text) = as_task
        .invoke(
            "artifact.get",
            1,
            json!({"artifactId": data["artifact"]["artifactId"]}),
        )
        .await;
    let iso_diff_text = diff_text["data"]["content"].as_str().unwrap().to_owned();
    assert!(
        iso_diff_text.contains("-    42\n+    43\n"),
        "{iso_diff_text}"
    );
    assert!(
        iso_diff_text.contains("Binary files a/assets/logo.bin and b/assets/logo.bin differ"),
        "{iso_diff_text}"
    );
    assert_eq!(
        count(&db, "SELECT COUNT(*) FROM command_workspace_diffs").await,
        1
    );

    // Diff of the source checkout against HEAD, bounded to selected paths;
    // binary entries carry digests and no hunks, links are never read.
    let src_diff = task
        .run_json(
            &mut ev,
            "diff.source.paths",
            &["workspace", "diff"],
            json!({"workspaceId": src, "paths": ["assets", "src/lib.rs"]}),
            &[],
        )
        .await;
    let data = &src_diff["data"];
    assert_eq!(data["base"]["kind"], "head", "{src_diff}");
    assert_eq!(data["base"]["commit"], head.as_str());
    assert_eq!(paths(&data["files"]), ["assets/logo.bin", "src/lib.rs"]);
    assert_eq!(
        change(&data["files"], "assets/logo.bin")["baseDigest"],
        sha(&binary(1))
    );
    let src_all = task
        .run(
            &mut ev,
            "diff.source.all",
            &["workspace", "diff", "--workspace-id", &src],
        )
        .await;
    let data = &src_all["data"];
    assert_eq!(data["totalFiles"], 7, "{src_all}");
    assert_eq!(change(&data["files"], "link-out")["hunks"], false);
    assert_eq!(change(&data["files"], "big.dat")["hunks"], false);
    let (_, all_text) = as_task
        .invoke(
            "artifact.get",
            1,
            json!({"artifactId": data["artifact"]["artifactId"]}),
        )
        .await;
    let src_diff_text = all_text["data"]["content"].as_str().unwrap().to_owned();
    assert!(
        src_diff_text.contains("-    41\n+    42\n"),
        "{src_diff_text}"
    );
    assert!(!src_diff_text.contains(CANARY));

    // A12 part: the user keeps editing the source; a diff against the
    // snapshot shows only what changed since isolation.
    std::fs::write(repo.join("src/lib.rs"), LIB_USER).unwrap();
    let since = task
        .run(
            &mut ev,
            "diff.source.since-snapshot",
            &[
                "workspace",
                "diff",
                "--workspace-id",
                &src,
                "--base-snapshot-id",
                &snapshot_id,
            ],
        )
        .await;
    let data = &since["data"];
    assert_eq!(data["base"]["kind"], "snapshot", "{since}");
    let lib = change(&data["files"], "src/lib.rs");
    assert_eq!(lib["baseDigest"], sha(LIB_DIRTY.as_bytes()));
    assert_eq!(lib["currentDigest"], sha(LIB_USER.as_bytes()));
    assert!(data["files"]
        .as_array()
        .unwrap()
        .iter()
        .all(|f| f["path"] != "README.md"));
    std::fs::write(repo.join("src/lib.rs"), LIB_DIRTY).unwrap();

    // Another task of the same project cannot reach the isolated workspace.
    let as_other = Http::task(port, &token2);
    for (command, arguments) in [
        ("workspace.status", json!({"workspaceId": iws})),
        ("workspace.diff", json!({"workspaceId": iws})),
        (
            "files.read",
            json!({"workspaceId": iws, "path": "src/lib.rs"}),
        ),
    ] {
        let (_, other) = as_other.invoke(command, 1, arguments).await;
        ev.record(
            &format!("other-task.{command}"),
            "http",
            json!(redact(&other.to_string(), &base)),
        );
        assert_error(&other, "not_found");
    }
    let (_, other_snapshot) = as_other
        .invoke(
            "workspace.diff",
            1,
            json!({"workspaceId": src, "baseSnapshotId": snapshot_id}),
        )
        .await;
    assert_error(&other_snapshot, "not_found");

    // A linked worktree isolates without touching its shared common dir.
    let linked_iso = task
        .run(
            &mut ev,
            "isolate.linked",
            &["workspace", "isolate", "--workspace-id", &linked_id],
        )
        .await;
    assert_eq!(linked_iso["status"], "succeeded", "{linked_iso}");
    assert_eq!(linked_iso["data"]["headCommit"], head.as_str());
    assert_eq!(linked_iso["data"]["selected"], json!([]));

    // A folder without its own repository is never inspected through a parent.
    let plain_status = task
        .run(
            &mut ev,
            "status.plain",
            &["workspace", "status", "--workspace-id", &plain_id],
        )
        .await;
    assert_eq!(
        plain_status["data"]["repository"],
        Value::Null,
        "{plain_status}"
    );
    assert_eq!(plain_status["data"]["dirty"], Value::Null);
    let nested_id = add_folder(&http, &p1, &repo.join("src")).await;
    let nested = task
        .run(
            &mut ev,
            "status.nested",
            &["workspace", "status", "--workspace-id", &nested_id],
        )
        .await;
    assert_eq!(nested["data"]["repository"], Value::Null, "{nested}");
    assert_eq!(nested["data"]["dirty"], Value::Null);
    let plain_iso = task
        .run(
            &mut ev,
            "isolate.plain",
            &["workspace", "isolate", "--workspace-id", &plain_id],
        )
        .await;
    assert_error(&plain_iso, "unsupported_snapshot");
    assert_eq!(plain_iso["error"]["details"]["reason"], "no_repository");

    // An operator without a task has no workspace authority.
    let (_, operator) = http
        .invoke("workspace.status", 1, json!({"workspaceId": src}))
        .await;
    assert_error(&operator, "task_not_found");

    assert_eq!(tree(&repo), repo_before, "source or .git changed");
    assert_eq!(tree(&linked), linked_before, "linked worktree changed");
    assert_eq!(tree(&outside), outside_before);
    let ran: Vec<String> = std::fs::read_dir(&markers)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".ran"))
        .collect();
    assert!(ran.is_empty(), "operator git programs ran: {ran:?}");
    let transcript = ev.transcript();
    for canary in [CANARY, ENV_CANARY, GITCFG_CANARY] {
        assert!(!transcript.contains(canary), "{canary} leaked");
        assert!(!iso_diff_text.contains(canary) && !src_diff_text.contains(canary));
    }
    assert!(!transcript.contains("example.invalid/repo.git"));
    let invocations: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT task_id, command_id, state FROM command_invocations ORDER BY created_at",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    assert!(invocations.iter().all(|(_, _, state)| state == "settled"));
    server.stop().await;

    let catalog = rushdino_common::commands::Catalog::compiled();
    let manifest = json!({
        "scenario": "H11 inspect and isolate a dirty coding workspace (A12 part, A01 status arm)",
        "commit": head_commit(),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "git": Command::new("git").arg("--version").output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned()).unwrap_or_default(),
        "catalogVersion": catalog.catalog_version,
        "catalogHash": catalog.hash(),
        "model": "recorded OpenAI-compatible stream (no live inference)",
        "backends": {"workspace": "in-process read-only Git plumbing and descriptor-relative copies", "process_supervisor": "sandbox_unavailable"},
        "fixtureTreeSha256": fixture_hash,
        "taskId": t1,
        "isolatedWorkspace": iws,
        "baseSnapshotId": snapshot_id,
        "runtimeHome": "disposable tempdir, removed after the test",
        "events": ev.events.len(),
    });
    let digests = json!({
        "source": {"before": repo_before, "after": tree(&repo)},
        "linked": {"before": linked_before, "after": tree(&linked)},
        "isolated": iws_tree,
        "baseManifest": manifest_ref,
    });
    let dir = support::write_evidence(
        "workspace_snapshots",
        &manifest,
        &ev.events,
        "cargo test -p rushdino-cli --test workspace_snapshots -- --nocapture\n",
        &[
            ("digests.json", redact(&serde_json::to_string_pretty(&digests).unwrap(), &base) + "\n"),
            ("isolated.diff", redact(&iso_diff_text, &base)),
            ("source-vs-head.diff", redact(&src_diff_text, &base)),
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
