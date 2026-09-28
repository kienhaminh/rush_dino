//! H12: integrate a recorded isolated diff into its source checkout while
//! preserving concurrent user edits (A12, A11, A06). Production
//! `build_app_with_state`, real migrations and listeners, the real `rushdino`
//! binary, HMAC and task credentials, a recorded LLM at the HTTP seam, a real
//! Git fixture with operator hooks, a concurrent user writer using the
//! production file primitive, and SQLite triggers that cut the journal.
//! Evidence goes to `$CARGO_TARGET_TMPDIR/workspace_integrate/`.
//!
//! Failure modes this guards:
//! - bytes other than the recorded diff's are applied: a later isolated
//!   edit, an unselected path, redacted or lossy diff text, or a diff taken
//!   against HEAD, another snapshot or another workspace;
//! - an artifact that did not come from `workspace.diff` (a copy made with
//!   `artifact.put`), an altered artifact blob, another task's diff or a
//!   truncated diff is accepted;
//! - the target is not the snapshot's source folder (another folder, the
//!   isolated workspace itself, another project);
//! - a mode change, an added executable file or a link in the diff is
//!   applied, silently skipped or partially applied instead of rejected
//!   before any write;
//! - a user edit made after isolation is overwritten, or a conflicting path
//!   blocks uncontested ones; a user mode change is overwritten;
//! - a user edit landing between preflight and apply is overwritten; the
//!   integration does not stop at it or does not report the applied prefix
//!   and the untouched remainder;
//! - an interruption after a write loses which files were written: the
//!   receipt, a same-ID resend or a restart claims rollback, reports a
//!   wrong prefix, or writes again;
//! - concurrent same-ID requests integrate twice; a changed payload reuses
//!   an ID;
//! - an approval-gated integration writes before the operator releases it;
//! - the target's Git state is committed, reset, cleaned or pushed, hooks
//!   run, or untracked/unrelated user files change;
//! - credentials or canaries appear in evidence.
use crate::support;

use std::{
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc,
    time::Duration,
};

use axum::{routing::post, Json, Router};
use rushdino_security::workspace_fs::{Condition, WorkspaceRoot};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use support::{
    assert_error, cli, free_port, head_commit, serve, start_server, write_home, Evidence, Http,
};

const SECRET: &str = "workspace-integrate-operator-secret-51c9";
const ENV_CANARY: &str = "ENV-CANARY-7a41";
const LIB: &str = "pub fn answer() -> u32 {\n    41\n}\n";
const LIB_DIRTY: &str = "pub fn answer() -> u32 {\n    42\n}\n";
const LIB_AGENT: &str = "pub fn answer() -> u32 {\n    43\n}\n";
const LIB_USER: &str = "pub fn answer() -> u32 {\n    44\n}\n";
const MAIN: &str = "fn main() {}\n";
const MAIN_AGENT: &str = "fn main() {\n    println!(\"agent\");\n}\n";
const MAIN_LATER: &str = "fn main() {\n    println!(\"later\");\n}\n";
const MAIN_USER: &str = "fn main() {\n    println!(\"user\");\n}\n";
const UTIL: &str = "pub fn util() {}\n";
const FEATURE: &str = "pub mod feature {}\n";
const GUIDE: &str = "# Guide\n";
const GUIDE_AGENT: &str = "# Guide\n\nUnselected agent edit.\n";
const NOTES: &str = "notes\n";
const NOTES_USER: &str = "notes\nuser line\n";
const RUN_SH: &str = "#!/bin/sh\necho build\n";

async fn recorded_llm(Json(_): Json<Value>) -> String {
    let usage = json!({"prompt_tokens": 40, "completion_tokens": 2, "total_tokens": 42});
    let chunk = json!({"choices": [{"index": 0, "delta": {"content": "done"}, "finish_reason": "stop"}], "usage": usage});
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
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
    out.replace(ENV_CANARY, "<env-canary>")
        .replace(&base.display().to_string(), "<base>")
}

/// Relative path -> digest and mode (or link target) for everything under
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

fn git_tree(root: &Path) -> Vec<Value> {
    tree(&root.join(".git"))
}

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

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

fn inode(path: &Path) -> u64 {
    std::fs::metadata(path).unwrap().ino()
}

/// A committed repository with operator hooks and fsmonitor that must never
/// run, then the user's uncommitted edit carried into isolation.
fn seed_repo(repo: &Path, markers: &Path, git_home: &Path) -> String {
    write_mode(&repo.join("src/lib.rs"), LIB.as_bytes(), 0o644);
    write_mode(&repo.join("src/main.rs"), MAIN.as_bytes(), 0o644);
    write_mode(&repo.join("src/util.rs"), UTIL.as_bytes(), 0o644);
    write_mode(&repo.join("assets/logo.bin"), &binary(1), 0o644);
    write_mode(&repo.join("docs/guide.md"), GUIDE.as_bytes(), 0o644);
    write_mode(&repo.join("notes.txt"), NOTES.as_bytes(), 0o644);
    write_mode(&repo.join("scripts/run.sh"), RUN_SH.as_bytes(), 0o755);
    write_mode(&repo.join(".gitignore"), b"target/\n.env\n", 0o644);
    git(repo, git_home, &["init", "-q"]);
    git(repo, git_home, &["add", "-A"]);
    git(repo, git_home, &["commit", "-q", "-m", "fixture"]);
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
        "pre-push",
        "post-merge",
    ] {
        write_mode(
            &repo.join(".git/hooks").join(hook),
            std::fs::read(canary(hook)).unwrap().as_slice(),
            0o755,
        );
    }
    let mut config = std::fs::read_to_string(repo.join(".git/config")).unwrap();
    config.push_str(&format!("[core]\n\tfsmonitor = {}\n", canary("fsmonitor")));
    std::fs::write(repo.join(".git/config"), config).unwrap();
    write_mode(&repo.join("src/lib.rs"), LIB_DIRTY.as_bytes(), 0o644);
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

fn rid() -> String {
    uuid::Uuid::new_v4().to_string()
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

/// Operator admission; returns (taskId, token).
async fn admit(http: &Http, project: &str, conversation: &str, grant: Value) -> (String, String) {
    let mut arguments = json!({
        "projectId": project,
        "conversationId": conversation,
        "objective": "idle",
        "mode": "reasoning",
    });
    if !grant.is_null() {
        arguments["grant"] = grant;
    }
    let (status, admitted) = http
        .post(
            "/api/commands/v1/tasks",
            &envelope("exec.task", &rid(), arguments),
        )
        .await;
    assert_eq!(status, 202, "{admitted}");
    let data = &admitted["data"];
    let run = data["runId"].as_str().unwrap();
    let (status, done) = http
        .get(&format!(
            "/api/runs/{run}/wait?timeoutMs=60000&requireTerminal=true"
        ))
        .await;
    assert_eq!(status, 200, "{done}");
    (
        data["taskId"].as_str().unwrap().to_owned(),
        data["credential"]["token"].as_str().unwrap().to_owned(),
    )
}

async fn call(http: &Http, command: &str, request_id: &str, arguments: Value) -> (u16, Value) {
    http.post(
        "/api/commands/v1/invoke",
        &envelope(command, request_id, arguments),
    )
    .await
}

async fn ok(http: &Http, command: &str, arguments: Value) -> Value {
    let (status, body) = call(http, command, &rid(), arguments).await;
    assert_eq!(status, 200, "{command}: {body}");
    assert_eq!(body["status"], "succeeded", "{body}");
    body["data"].clone()
}

/// Isolates `src` of the task's folder; returns (workspaceId, snapshotId, tree root).
async fn isolate(http: &Http, home: &Path, folder: &str) -> (String, String, PathBuf) {
    let data = ok(http, "workspace.isolate", json!({"workspaceId": folder})).await;
    let iws = data["workspaceId"].as_str().unwrap().to_owned();
    let root = home.join("command-workspaces").join(&iws).join("tree");
    assert!(root.is_dir(), "{}", root.display());
    (
        iws,
        data["baseSnapshotId"].as_str().unwrap().to_owned(),
        root,
    )
}

async fn diff(http: &Http, workspace: &str, paths: Option<Value>) -> Value {
    let mut arguments = json!({"workspaceId": workspace});
    if let Some(paths) = paths {
        arguments["paths"] = paths;
    }
    ok(http, "workspace.diff", arguments).await
}

fn artifact_id(diff: &Value) -> String {
    diff["artifact"]["artifactId"].as_str().unwrap().to_owned()
}

fn integrate_args(iws: &str, target: &str, snapshot: &str, artifact: &str) -> Value {
    json!({
        "workspaceId": iws,
        "targetWorkspaceId": target,
        "baseSnapshotId": snapshot,
        "diffArtifactId": artifact,
    })
}

fn paths(items: &Value) -> Vec<String> {
    items
        .as_array()
        .unwrap_or_else(|| panic!("not a list: {items}"))
        .iter()
        .map(|c| match c {
            Value::String(path) => path.clone(),
            _ => c["path"].as_str().unwrap().to_owned(),
        })
        .collect()
}

fn entry<'a>(items: &'a Value, path: &str) -> &'a Value {
    items
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["path"] == path)
        .unwrap_or_else(|| panic!("no entry for {path}: {items}"))
}

fn step_states(steps: &Value) -> Vec<(String, String)> {
    steps
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["path"].as_str().unwrap().to_owned(),
                s["state"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

fn pairs(items: &[(&str, &str)]) -> Vec<(String, String)> {
    items
        .iter()
        .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
        .collect()
}

async fn journal_state(db: &SqlitePool, request_id: &str, path: &str) -> Option<String> {
    sqlx::query_scalar(
        "SELECT f.state FROM command_workspace_integration_files f \
         JOIN command_workspace_integrations i ON i.id = f.integration_id \
         WHERE i.request_id = ? AND f.path = ?",
    )
    .bind(request_id)
    .bind(path)
    .fetch_optional(db)
    .await
    .unwrap()
}

async fn count(db: &SqlitePool, sql: &str, bind: &str) -> i64 {
    sqlx::query_scalar(sql)
        .bind(bind)
        .fetch_one(db)
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"))
}

/// Nothing a rejected integration could have touched changed.
fn unchanged(repo: &Path, before: &[Value], case: &str) {
    assert_eq!(tree(repo), before, "{case}: the target changed");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn recorded_diffs_integrate_without_overwriting_user_edits() {
    let mut ev = Evidence::default();
    let llm_base = serve(Router::new().route("/v1/chat/completions", post(recorded_llm))).await;
    let base_dir = tempfile::tempdir().expect("fixture base");
    let base = base_dir.path().canonicalize().unwrap();
    let home = base.join("home");
    let repo = base.join("repo");
    let other = base.join("other");
    let markers = base.join("markers");
    let git_home = base.join("git-home");
    for dir in [&repo, &other, &markers, &git_home] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(other.join("keep.txt"), "other\n").unwrap();
    let head = seed_repo(&repo, &markers, &git_home);
    let fixture_hash = sha(json!(tree(&repo)).to_string().as_bytes());
    let git_before = git_tree(&repo);
    let initial = tree(&repo);

    let port = free_port();
    let config = write_home(&home, port, true, SECRET, Some(&llm_base));
    let mut server = start_server(&home, config.clone()).await;
    let http = Http::new(port, Some(SECRET));
    let db = SqlitePool::connect(&format!("sqlite://{}", home.join("data.db").display()))
        .await
        .expect("observe db");

    let (p1, src, c1) = create_project(&http, "alpha", &repo).await;
    let other_id = add_folder(&http, &p1, &other).await;
    let (t1, token1) = admit(&http, &p1, &c1, Value::Null).await;
    let th = Http::task(port, &token1);

    let listed = ok(&th, "catalog.list", json!({"scope": "workspace"})).await;
    let ids: Vec<&str> = listed["items"]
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
    let described = ok(
        &th,
        "catalog.describe",
        json!({"commandId": "workspace.integrate"}),
    )
    .await;
    ev.record("catalog.integrate", "http", described.clone());

    // --- I1: the agent's isolated changes; a selected diff over src and assets.
    let (i1, s1, i1_root) = isolate(&th, &home, &src).await;
    let patch = json!({"workspaceId": i1, "path": "src/lib.rs", "expectedDigest": sha(LIB_DIRTY.as_bytes()),
                       "replacements": [{"oldText": "42", "newText": "43", "replaceAll": false}]});
    ok(&th, "files.patch", patch).await;
    ok(
        &th,
        "files.write",
        json!({"workspaceId": i1, "path": "src/main.rs", "content": MAIN_AGENT, "expectedDigest": sha(MAIN.as_bytes())}),
    )
    .await;
    write_mode(
        &i1_root.join("src/feature/mod.rs"),
        FEATURE.as_bytes(),
        0o644,
    );
    std::fs::remove_file(i1_root.join("src/util.rs")).unwrap();
    write_mode(&i1_root.join("assets/logo.bin"), &binary(3), 0o644);
    write_mode(
        &i1_root.join("docs/guide.md"),
        GUIDE_AGENT.as_bytes(),
        0o644,
    );
    let d1 = diff(&th, &i1, Some(json!(["src", "assets"]))).await;
    ev.record("diff.d1", "http", d1.clone());
    assert_eq!(
        paths(&d1["files"]),
        [
            "assets/logo.bin",
            "src/feature/mod.rs",
            "src/lib.rs",
            "src/main.rs",
            "src/util.rs"
        ]
    );
    let a1 = artifact_id(&d1);

    // The user keeps working in the checkout meanwhile.
    write_mode(&repo.join("src/lib.rs"), LIB_USER.as_bytes(), 0o644);
    write_mode(&repo.join("notes.txt"), NOTES_USER.as_bytes(), 0o644);
    write_mode(&repo.join("scratch.txt"), b"untracked\n", 0o644);
    let before = tree(&repo);

    // --- Provenance, target and snapshot checks reject before any write.
    let copy = ok(
        &th,
        "artifact.get",
        json!({"artifactId": a1, "maxBytes": 65536}),
    )
    .await;
    let copied = ok(
        &th,
        "artifact.put",
        json!({"content": copy["content"], "encoding": "utf8", "mimeType": "text/x-diff"}),
    )
    .await;
    let copied_id = copied["artifactId"].as_str().unwrap();
    let head_diff = diff(&th, &src, None).await;
    let (i2, s2, i2_root) = isolate(&th, &home, &src).await;
    let rejections = [
        (
            "copied-artifact",
            integrate_args(&i1, &src, &s1, copied_id),
            "invalid_arguments",
            "not_a_recorded_diff",
        ),
        (
            "head-diff",
            integrate_args(&i1, &src, &s1, &artifact_id(&head_diff)),
            "invalid_arguments",
            "diff_provenance",
        ),
        (
            "wrong-target-folder",
            integrate_args(&i1, &other_id, &s1, &a1),
            "invalid_arguments",
            "wrong_target",
        ),
        (
            "target-is-isolated",
            integrate_args(&i1, &i2, &s1, &a1),
            "invalid_arguments",
            "wrong_target",
        ),
        (
            "source-not-isolated",
            integrate_args(&src, &src, &s1, &a1),
            "invalid_arguments",
            "not_isolated",
        ),
        (
            "wrong-snapshot",
            integrate_args(&i1, &src, &s2, &a1),
            "invalid_arguments",
            "wrong_snapshot",
        ),
        (
            "diff-of-other-workspace",
            integrate_args(&i2, &src, &s2, &a1),
            "invalid_arguments",
            "diff_provenance",
        ),
    ];
    for (case, arguments, code, reason) in rejections {
        let (_, body) = call(&th, "workspace.integrate", &rid(), arguments).await;
        ev.record(&format!("reject.{case}"), "http", body.clone());
        assert_error(&body, code);
        assert_eq!(body["error"]["details"]["reason"], reason, "{case}: {body}");
        unchanged(&repo, &before, case);
    }

    // Another task cannot name this task's workspace or diff.
    let c2 = new_conversation(&http, &p1, "other task").await;
    let (_t2, token2) = admit(&http, &p1, &c2, Value::Null).await;
    let th2 = Http::task(port, &token2);
    let (_, foreign) = call(
        &th2,
        "workspace.integrate",
        &rid(),
        integrate_args(&i1, &src, &s1, &a1),
    )
    .await;
    ev.record("reject.other-task", "http", foreign.clone());
    assert_error(&foreign, "not_found");
    unchanged(&repo, &before, "other task");

    // An altered artifact blob is refused.
    let blob = home
        .join("command-artifacts/blobs")
        .join(&d1["artifact"]["sha256"].as_str().unwrap()[..2])
        .join(d1["artifact"]["sha256"].as_str().unwrap());
    let original = std::fs::read(&blob).unwrap();
    std::fs::set_permissions(&blob, std::fs::Permissions::from_mode(0o644)).unwrap();
    let mut altered = original.clone();
    altered[0] ^= 1;
    std::fs::write(&blob, &altered).unwrap();
    let (_, body) = call(
        &th,
        "workspace.integrate",
        &rid(),
        integrate_args(&i1, &src, &s1, &a1),
    )
    .await;
    ev.record("reject.altered-artifact", "http", body.clone());
    assert_error(&body, "execution_failed");
    assert_eq!(body["error"]["details"]["reason"], "artifact_altered");
    unchanged(&repo, &before, "altered artifact");
    std::fs::write(&blob, &original).unwrap();

    // The isolated tree changed after the diff was recorded.
    write_mode(&i1_root.join("src/main.rs"), MAIN_LATER.as_bytes(), 0o644);
    let (_, body) = call(
        &th,
        "workspace.integrate",
        &rid(),
        integrate_args(&i1, &src, &s1, &a1),
    )
    .await;
    ev.record("reject.isolated-changed", "http", body.clone());
    assert_error(&body, "content_conflict");
    assert_eq!(body["error"]["details"]["reason"], "isolated_changed");
    assert_eq!(body["error"]["details"]["paths"], json!(["src/main.rs"]));
    unchanged(&repo, &before, "isolated changed");
    write_mode(&i1_root.join("src/main.rs"), MAIN_AGENT.as_bytes(), 0o644);

    // Path modes and links in a diff are rejected as a whole.
    std::fs::set_permissions(
        i2_root.join("src/main.rs"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    write_mode(&i2_root.join("src/tool.sh"), b"#!/bin/sh\n", 0o755);
    std::os::unix::fs::symlink("../notes.txt", i2_root.join("src/link")).unwrap();
    write_mode(&i2_root.join("src/ok.rs"), b"// ok\n", 0o644);
    let d2 = diff(&th, &i2, None).await;
    let (_, body) = call(
        &th,
        "workspace.integrate",
        &rid(),
        integrate_args(&i2, &src, &s2, &artifact_id(&d2)),
    )
    .await;
    ev.record("reject.path-modes", "http", body.clone());
    assert_error(&body, "unsupported_snapshot");
    let unsupported = &body["error"]["details"]["unsupported"];
    assert_eq!(
        paths(unsupported),
        ["src/link", "src/main.rs", "src/tool.sh"],
        "{body}"
    );
    assert_eq!(entry(unsupported, "src/link")["reason"], "symlink");
    assert_eq!(entry(unsupported, "src/main.rs")["reason"], "mode_change");
    assert_eq!(entry(unsupported, "src/tool.sh")["reason"], "executable");
    unchanged(&repo, &before, "path modes");
    assert!(!repo.join("src/ok.rs").exists());
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM command_workspace_integrations WHERE task_id = ?",
            &t1
        )
        .await,
        0,
        "no rejected integration journaled"
    );

    // --- A12 via the CLI: uncontested changes apply, the user's edit wins.
    let lib_inode = inode(&repo.join("src/lib.rs"));
    let main_request = rid();
    let args_file = base.join("integrate-args.json");
    std::fs::write(&args_file, integrate_args(&i1, &src, &s1, &a1).to_string()).unwrap();
    let cli_args = [
        "workspace",
        "integrate",
        "--args-file",
        args_file.to_str().unwrap(),
        "--request-id",
        &main_request,
        "--task-id",
        &t1,
    ];
    let out = cli(&home, &cli_args).await;
    ev.record(
        "A12.integrate",
        "cli",
        json!({"exit": out.code, "stdout": redact(&out.stdout, &base), "stderr": redact(&out.stderr, &base)}),
    );
    let integrated = out.envelope();
    assert_error(&integrated, "content_conflict");
    assert_eq!(out.code, 4);
    let details = integrated["error"]["details"].clone();
    assert_eq!(details["state"], "conflicts", "{details}");
    assert_eq!(
        paths(&details["applied"]),
        [
            "assets/logo.bin",
            "src/feature/mod.rs",
            "src/main.rs",
            "src/util.rs"
        ]
    );
    assert_eq!(
        entry(&details["applied"], "src/util.rs")["change"],
        "deleted"
    );
    assert_eq!(
        entry(&details["applied"], "src/feature/mod.rs")["createdDirs"],
        json!(["src/feature"])
    );
    assert_eq!(
        entry(&details["applied"], "src/main.rs")["newDigest"],
        sha(MAIN_AGENT.as_bytes())
    );
    let conflict = entry(&details["conflicts"], "src/lib.rs");
    assert_eq!(conflict["reason"], "content_changed");
    assert_eq!(conflict["phase"], "preflight");
    assert_eq!(conflict["baseDigest"], sha(LIB_DIRTY.as_bytes()));
    assert_eq!(conflict["currentDigest"], sha(LIB_USER.as_bytes()));
    assert_eq!(conflict["newDigest"], sha(LIB_AGENT.as_bytes()));
    assert_eq!(details["notApplied"], json!([]));
    assert_eq!(details["alreadyApplied"], json!([]));
    let journal_ref = details["journalArtifact"].clone();
    let journal = ok(
        &th,
        "artifact.get",
        json!({"artifactId": journal_ref["artifactId"], "maxBytes": 65536}),
    )
    .await;
    let journal: Value = serde_json::from_str(journal["content"].as_str().unwrap()).unwrap();
    assert_eq!(journal["diffArtifactId"], a1.as_str());
    assert_eq!(
        step_states(&journal["steps"]),
        pairs(&[
            ("assets/logo.bin", "applied"),
            ("src/feature/mod.rs", "applied"),
            ("src/lib.rs", "conflict"),
            ("src/main.rs", "applied"),
            ("src/util.rs", "applied"),
        ])
    );
    assert_eq!(read(&repo.join("src/lib.rs")), LIB_USER);
    assert_eq!(inode(&repo.join("src/lib.rs")), lib_inode);
    assert_eq!(read(&repo.join("src/main.rs")), MAIN_AGENT);
    assert_eq!(read(&repo.join("src/feature/mod.rs")), FEATURE);
    assert!(!repo.join("src/util.rs").exists());
    assert_eq!(
        std::fs::read(repo.join("assets/logo.bin")).unwrap(),
        binary(3)
    );
    assert_eq!(read(&repo.join("docs/guide.md")), GUIDE, "unselected path");
    assert_eq!(read(&repo.join("notes.txt")), NOTES_USER);
    assert_eq!(read(&repo.join("scratch.txt")), "untracked\n");
    assert_eq!(git_tree(&repo), git_before, "the target's .git changed");
    let after_main = tree(&repo);

    // Same-ID retry replays; a fresh ID finds everything already applied.
    let out = cli(&home, &cli_args).await;
    let replay = out.envelope();
    ev.record("A06.same-id-cli", "cli", replay.clone());
    assert_eq!(replay["replayed"], true);
    assert_eq!(replay["error"], integrated["error"]);
    assert_eq!(tree(&repo), after_main);
    let (_, rerun) = call(
        &th,
        "workspace.integrate",
        &rid(),
        integrate_args(&i1, &src, &s1, &a1),
    )
    .await;
    ev.record("A12.rerun", "http", rerun.clone());
    assert_error(&rerun, "content_conflict");
    let rerun_details = &rerun["error"]["details"];
    assert_eq!(rerun_details["applied"], json!([]));
    assert_eq!(
        rerun_details["alreadyApplied"],
        json!([
            "assets/logo.bin",
            "src/feature/mod.rs",
            "src/main.rs",
            "src/util.rs"
        ])
    );
    assert_eq!(paths(&rerun_details["conflicts"]), ["src/lib.rs"]);
    assert_eq!(tree(&repo), after_main);
    let (_, changed) = call(
        &th,
        "workspace.integrate",
        &main_request,
        integrate_args(&i2, &src, &s2, &artifact_id(&d2)),
    )
    .await;
    ev.record("A06.changed-payload", "http", changed.clone());
    assert_error(&changed, "request_conflict");

    // A user mode change is a conflict too.
    let (i3, s3, i3_root) = isolate(&th, &home, &src).await;
    write_mode(&i3_root.join("notes.txt"), b"agent notes\n", 0o644);
    let d3 = diff(&th, &i3, None).await;
    std::fs::set_permissions(
        repo.join("notes.txt"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    let (_, body) = call(
        &th,
        "workspace.integrate",
        &rid(),
        integrate_args(&i3, &src, &s3, &artifact_id(&d3)),
    )
    .await;
    ev.record("A12.user-mode-change", "http", body.clone());
    assert_error(&body, "content_conflict");
    assert_eq!(
        entry(&body["error"]["details"]["conflicts"], "notes.txt")["reason"],
        "mode_changed"
    );
    assert_eq!(read(&repo.join("notes.txt")), NOTES_USER);
    std::fs::set_permissions(
        repo.join("notes.txt"),
        std::fs::Permissions::from_mode(0o644),
    )
    .unwrap();

    // --- A12 late conflict: a user write lands between preflight and apply.
    let (i4, s4, i4_root) = isolate(&th, &home, &src).await;
    write_mode(&i4_root.join("src/alpha.rs"), b"// alpha\n", 0o644);
    write_mode(&i4_root.join("src/main.rs"), MAIN_LATER.as_bytes(), 0o644);
    write_mode(&i4_root.join("src/zeta.rs"), b"// zeta\n", 0o644);
    let d4 = diff(&th, &i4, None).await;
    let (ready_tx, ready_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let user_repo = repo.clone();
    let writer = std::thread::spawn(move || {
        let root = WorkspaceRoot::open(&user_repo, &[]).unwrap();
        let rel = root.relative("src/main.rs").unwrap();
        root.replace(
            &rel,
            Condition::Digest(&sha(MAIN_AGENT.as_bytes())),
            MAIN_USER.as_bytes(),
            |_| {
                ready_tx.send(()).unwrap();
                release_rx.recv().unwrap();
                Ok(())
            },
        )
        .map(|_| ())
        .map_err(|e| format!("{e:?}"))
    });
    ready_rx.recv().unwrap();
    let late_request = rid();
    let late_th = Http::task(port, &token1);
    let late_args = integrate_args(&i4, &src, &s4, &artifact_id(&d4));
    let late_id = late_request.clone();
    let late =
        tokio::spawn(
            async move { call(&late_th, "workspace.integrate", &late_id, late_args).await },
        );
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while journal_state(&db, &late_request, "src/alpha.rs")
        .await
        .as_deref()
        != Some("applied")
    {
        assert!(std::time::Instant::now() < deadline, "step 1 never applied");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(
        journal_state(&db, &late_request, "src/main.rs")
            .await
            .as_deref(),
        Some("pending")
    );
    release_tx.send(()).unwrap();
    writer.join().unwrap().expect("user write");
    let (_, body) = late.await.unwrap();
    ev.record("A12.late-conflict", "http", body.clone());
    assert_error(&body, "content_conflict");
    let details = &body["error"]["details"];
    assert_eq!(details["state"], "stopped", "{body}");
    assert_eq!(paths(&details["applied"]), ["src/alpha.rs"]);
    let late_conflict = entry(&details["conflicts"], "src/main.rs");
    assert_eq!(late_conflict["phase"], "apply");
    assert_eq!(late_conflict["currentDigest"], sha(MAIN_USER.as_bytes()));
    assert_eq!(details["notApplied"], json!(["src/zeta.rs"]));
    assert_eq!(read(&repo.join("src/main.rs")), MAIN_USER);
    assert_eq!(read(&repo.join("src/alpha.rs")), "// alpha\n");
    let (status, late_receipt) = th
        .get(&format!("/api/commands/v1/receipts/{late_request}"))
        .await;
    ev.record(
        "A12.late-conflict-receipt",
        "http",
        json!({"status": status, "body": late_receipt}),
    );
    assert_eq!(late_receipt["replayed"], true);
    assert_eq!(late_receipt["error"], body["error"]);
    assert!(!repo.join("src/zeta.rs").exists());
    assert_eq!(git_tree(&repo), git_before);

    // --- A11: interrupted after the second write, before it is journaled
    // and before the receipt settles.
    let (i5, s5, i5_root) = isolate(&th, &home, &src).await;
    for name in ["c1", "c2", "c3"] {
        write_mode(
            &i5_root.join(format!("src/{name}.rs")),
            format!("// {name}\n").as_bytes(),
            0o644,
        );
    }
    let d5 = diff(&th, &i5, None).await;
    let cut_request = rid();
    for sql in [
        "CREATE TRIGGER cut_mark BEFORE UPDATE ON command_workspace_integration_files \
         WHEN NEW.state = 'applied' AND NEW.path = 'src/c2.rs' \
         BEGIN SELECT RAISE(ABORT, 'interrupted'); END"
            .to_owned(),
        format!(
            "CREATE TRIGGER cut_settle BEFORE UPDATE ON command_invocations \
             WHEN NEW.state = 'settled' AND OLD.request_id = '{cut_request}' \
             BEGIN SELECT RAISE(ABORT, 'interrupted'); END"
        ),
    ] {
        sqlx::query(&sql).execute(&db).await.unwrap();
    }
    let cut_args = integrate_args(&i5, &src, &s5, &artifact_id(&d5));
    let (_, cut) = call(&th, "workspace.integrate", &cut_request, cut_args.clone()).await;
    ev.record("A11.cut-response", "http", cut.clone());
    let c1_inode = inode(&repo.join("src/c1.rs"));
    let c2_inode = inode(&repo.join("src/c2.rs"));
    assert!(!repo.join("src/c3.rs").exists());
    let (status, unknown) = th
        .get(&format!("/api/commands/v1/receipts/{cut_request}"))
        .await;
    ev.record(
        "A11.receipt-unsettled",
        "http",
        json!({"status": status, "body": unknown}),
    );
    assert_eq!(unknown["status"], "unknown", "{unknown}");
    let outcome = &unknown["operationOutcomes"][0];
    assert_eq!(outcome["kind"], "workspace_integrate", "{unknown}");
    assert_eq!(
        step_states(&outcome["steps"]),
        pairs(&[
            ("src/c1.rs", "applied"),
            ("src/c2.rs", "applying"),
            ("src/c3.rs", "pending"),
        ])
    );
    let (_, resent) = call(&th, "workspace.integrate", &cut_request, cut_args.clone()).await;
    ev.record("A11.resend-unsettled", "http", resent.clone());
    assert_error(&resent, "execution_failed");
    assert_eq!(resent["error"]["details"]["state"], "unknown");
    assert_eq!(
        resent["error"]["details"]["effect"]["kind"], "workspace_integrate",
        "{resent}"
    );
    assert!(!repo.join("src/c3.rs").exists());

    server.stop().await;
    for sql in ["DROP TRIGGER cut_mark", "DROP TRIGGER cut_settle"] {
        sqlx::query(sql).execute(&db).await.unwrap();
    }
    server = start_server(&home, config.clone()).await;
    let (status, revoked) = call(&th, "system.health", &rid(), json!({})).await;
    assert_eq!(status, 401, "a restart revokes task credentials: {revoked}");
    let th = Http::task(port, &support::renew(&http, &home, &t1).await);
    let (status, recovered) = th
        .get(&format!("/api/commands/v1/receipts/{cut_request}"))
        .await;
    ev.record(
        "A11.receipt-after-restart",
        "http",
        json!({"status": status, "body": recovered}),
    );
    assert_error(&recovered, "execution_failed");
    let details = &recovered["error"]["details"];
    assert_eq!(details["state"], "interrupted", "{recovered}");
    assert_eq!(paths(&details["applied"]), ["src/c1.rs", "src/c2.rs"]);
    assert_eq!(details["notApplied"], json!(["src/c3.rs"]));
    assert_eq!(details["conflicts"], json!([]));
    let (_, resent) = call(&th, "workspace.integrate", &cut_request, cut_args).await;
    ev.record("A11.resend-after-restart", "http", resent.clone());
    assert_eq!(resent["replayed"], true);
    assert_eq!(resent["error"], recovered["error"]);
    assert_eq!(inode(&repo.join("src/c1.rs")), c1_inode);
    assert_eq!(inode(&repo.join("src/c2.rs")), c2_inode);
    assert!(!repo.join("src/c3.rs").exists(), "no write after recovery");

    // --- A06: concurrent same-ID requests integrate once.
    let (i6, s6, i6_root) = isolate(&th, &home, &src).await;
    write_mode(&i6_root.join("src/once.rs"), b"// once\n", 0o644);
    let d6 = diff(&th, &i6, None).await;
    let once_request = rid();
    let once_args = integrate_args(&i6, &src, &s6, &artifact_id(&d6));
    let (x, y) = tokio::join!(
        call(&th, "workspace.integrate", &once_request, once_args.clone()),
        call(&th, "workspace.integrate", &once_request, once_args.clone()),
    );
    ev.record("A06.concurrent", "http", json!([x.1, y.1]));
    for (status, body) in [&x, &y] {
        assert_eq!(*status, 200, "{body}");
        assert_eq!(body["data"]["state"], "integrated", "{body}");
    }
    assert_eq!(x.1["data"]["integrationId"], y.1["data"]["integrationId"]);
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM command_workspace_integrations WHERE request_id = ?",
            &once_request
        )
        .await,
        1
    );
    assert_eq!(read(&repo.join("src/once.rs")), "// once\n");

    // --- Approval-gated integration waits for the operator.
    let c3 = new_conversation(&http, &p1, "gated").await;
    let (t3, token3) = admit(
        &http,
        &p1,
        &c3,
        json!({"approvalRequired": ["workspace.integrate"]}),
    )
    .await;
    let th3 = Http::task(port, &token3);
    let (i7, s7, i7_root) = isolate(&th3, &home, &src).await;
    write_mode(&i7_root.join("src/gated.rs"), b"// gated\n", 0o644);
    let d7 = diff(&th3, &i7, None).await;
    let gated_request = rid();
    let gated_args = integrate_args(&i7, &src, &s7, &artifact_id(&d7));
    let (status, pending) = call(
        &th3,
        "workspace.integrate",
        &gated_request,
        gated_args.clone(),
    )
    .await;
    ev.record("approval.pending", "http", pending.clone());
    assert_eq!(status, 202, "{pending}");
    assert_eq!(pending["status"], "awaiting_approval");
    assert!(!repo.join("src/gated.rs").exists(), "wrote before approval");
    let approval = pending["data"]["approvalId"].as_str().unwrap();
    let version = pending["data"]["version"].as_i64().unwrap();
    let (status, released) = call(
        &http,
        "approval.resolve",
        &rid(),
        json!({"approvalId": approval, "expectedVersion": version, "decision": "approve"}),
    )
    .await;
    ev.record("approval.released", "http", released.clone());
    assert_eq!(status, 200, "{released}");
    assert_eq!(released["data"]["state"], "released");
    assert_eq!(
        released["data"]["release"]["status"], "succeeded",
        "{released}"
    );
    assert_eq!(read(&repo.join("src/gated.rs")), "// gated\n");
    let (_, replay) = call(&th3, "workspace.integrate", &gated_request, gated_args).await;
    assert_eq!(replay["replayed"], true);
    assert_eq!(replay["data"]["state"], "integrated");
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM command_workspace_integrations WHERE task_id = ?",
            &t3
        )
        .await,
        1
    );

    // --- The target's Git state is untouched and no operator program ran.
    assert_eq!(git_tree(&repo), git_before, "the target's .git changed");
    assert_eq!(
        git(&repo, &git_home, &["rev-parse", "HEAD"]),
        head,
        "HEAD moved"
    );
    let ran: Vec<String> = std::fs::read_dir(&markers)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".ran"))
        .collect();
    assert!(ran.is_empty(), "operator git programs ran: {ran:?}");
    assert_eq!(read(&repo.join("scratch.txt")), "untracked\n");
    let final_tree = tree(&repo);
    let transcript = ev.transcript();
    assert!(!transcript.contains(ENV_CANARY), "env canary leaked");
    let journals: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT request_id, state, diff_artifact_id FROM command_workspace_integrations \
         ORDER BY created_at",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    let steps: Vec<(String, i64, String, String)> = sqlx::query_as(
        "SELECT integration_id, seq, path, state FROM command_workspace_integration_files \
         ORDER BY integration_id, seq",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    server.stop().await;

    let catalog = rushdino_common::commands::Catalog::compiled();
    let manifest = json!({
        "scenario": "H12 integrate a recorded isolated diff while preserving concurrent user changes (A12, A11, A06)",
        "commit": head_commit(),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "git": Command::new("git").arg("--version").output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned()).unwrap_or_default(),
        "catalogVersion": catalog.catalog_version,
        "catalogHash": catalog.hash(),
        "model": "recorded OpenAI-compatible stream (no live inference)",
        "backends": {"workspace": "in-process descriptor-relative writes; no Git invoked on the target", "process_supervisor": "not used"},
        "fixtureTreeSha256": fixture_hash,
        "headCommit": head,
        "taskIds": [t1, t3],
        "runtimeHome": "disposable tempdir, removed after the test",
        "events": ev.events.len(),
    });
    let digests = json!({
        "initial": initial,
        "beforeIntegrate": before,
        "afterMainIntegrate": after_main,
        "final": final_tree,
        "gitBefore": git_before,
    });
    let dir = support::write_evidence(
        "workspace_integrate",
        &manifest,
        &ev.events
            .iter()
            .map(|e| serde_json::from_str(&redact(&e.to_string(), &base)).unwrap())
            .collect::<Vec<Value>>(),
        "cargo test -p rushdino-cli --test it workspace_integrate:: -- --nocapture\n",
        &[
            (
                "digests.json",
                redact(&serde_json::to_string_pretty(&digests).unwrap(), &base) + "\n",
            ),
            (
                "journals.json",
                serde_json::to_string_pretty(&json!({
                    "integrations": journals.iter().map(|(r, s, a)| json!({"requestId": r, "state": s, "diffArtifactId": a})).collect::<Vec<_>>(),
                    "steps": steps.iter().map(|(i, n, p, s)| json!({"integrationId": i, "seq": n, "path": p, "state": s})).collect::<Vec<_>>(),
                }))
                .unwrap()
                    + "\n",
            ),
        ],
    );
    eprintln!("evidence: {}", dir.display());
}
