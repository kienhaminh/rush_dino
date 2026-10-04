//! `bash` runs under Seatbelt: it can write only in the agent's workspace, the temp directories and
//! package caches, and cannot touch the runtime's credentials or database; reads and the network stay open.
//!
//! Failure modes this guards:
//! - a command writes outside the workspace, directly or through a script it wrote first, and the command Jev/the detector missed does lasting harm;
//! - `credentials.toml` or `data.db` is read or changed through a name the text check misses;
//! - the sandbox hides the cause: a refused write looks like a generic failure and the model retries blindly;
//! - everyday tools break: `mktemp`, `git`, `python3`, a local HTTP request, or reading outside the workspace;
//! - a delegate's workspace is not its own, so it writes into Main's or reaches nothing;
//! - no `cwd` resolves against the server's process directory instead of the workspace;
//! - the command runs unsandboxed when `sandbox-exec` is present.
//!
//! Skips where Seatbelt is unavailable. Writes `bash_sandbox.json` to `$CARGO_TARGET_TMPDIR`.
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use axum::{routing::get, Router};
use reqwest::Method;
use rushdino_agent::seatbelt;
use serde_json::{json, Value};
use tokio::net::TcpListener;

use crate::support::{server::write_artifact, tool_llm::ToolHarness};

async fn bash(h: &ToolHarness, args: Value) -> String {
    h.tool("desktop", "bash", args).await
}

async fn create_scout(h: &ToolHarness) {
    h.api
        .post(
            "/api/agents",
            json!({
                "name": "scout",
                "description": "Runs shell commands",
                "systemPrompt": "You are Scout, a teammate.",
                "tools": "read, bash, agent_inbox",
                "create": true,
            }),
        )
        .await;
}

async fn run_scout(h: &ToolHarness, steps: Vec<Vec<Value>>) {
    let task = json!({"steps": steps}).to_string();
    let message = json!({"tool": "delegate", "args": {"agent_name": "scout", "task": task}});
    let (status, run) = h
        .api
        .call(
            Method::POST,
            "/api/runs",
            Some(json!({"message": message.to_string(), "conversationId": "desktop"})),
        )
        .await;
    assert!(status.is_success(), "{run}");
    let id = run["id"].as_str().expect("run id");
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let waited = h
            .api
            .get(&format!(
                "/api/runs/{id}/wait?timeoutMs=200&requireTerminal=true"
            ))
            .await;
        let state = waited["state"].as_str().unwrap_or_default();
        if matches!(state, "completed" | "failed" | "aborted") {
            assert_eq!(state, "completed", "{waited}");
            return;
        }
        assert!(Instant::now() < deadline, "run {id} stuck in {state}");
    }
}

fn scout_results(h: &ToolHarness) -> Vec<String> {
    let requests = h.requests.lock().unwrap();
    let scout = requests
        .iter()
        .rfind(|request| {
            request["messages"][0]["content"]
                .as_str()
                .is_some_and(|system| system.contains("You are Scout"))
        })
        .expect("a request made as Scout");
    scout["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .filter(|message| message["role"] == "tool")
        .filter_map(|message| message["content"].as_str().map(str::to_owned))
        .collect()
}

fn find(root: &Path, name: &str) -> Option<PathBuf> {
    for entry in std::fs::read_dir(root).ok()?.flatten() {
        let path = entry.path();
        if path.file_name().is_some_and(|n| n == name) {
            return Some(path);
        }
        if path.is_dir() && !path.is_symlink() {
            if let Some(found) = find(&path, name) {
                return Some(found);
            }
        }
    }
    None
}

#[tokio::test]
async fn bash_writes_only_in_its_workspace() {
    if !seatbelt::available() {
        return;
    }
    let home = tempfile::tempdir().expect("temp home");
    let outside = Path::new(env!("CARGO_TARGET_TMPDIR")).join("bash_sandbox");
    let _ = std::fs::remove_dir_all(&outside);
    std::fs::create_dir_all(outside.join("victim")).expect("outside dir");
    std::fs::write(outside.join("victim/keep.txt"), "keep").expect("victim file");
    let outside = outside.canonicalize().expect("canonical outside");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    create_scout(&h).await;
    let mut outcomes = Vec::new();

    let ok = bash(
        &h,
        json!({"command": "echo inside > made.txt && cat made.txt"}),
    )
    .await;
    assert!(ok.contains("inside"), "{ok}");
    assert!(
        home.path().join("made.txt").exists(),
        "default cwd is the workspace"
    );
    outcomes.push(json!({"case": "write in workspace", "ran": true}));

    let escape = outside.join("escape.txt");
    let denied = bash(
        &h,
        json!({"command": format!("echo escaped > {}", escape.display())}),
    )
    .await;
    assert!(denied.contains("Operation not permitted"), "{denied}");
    assert!(
        denied.contains("sandbox"),
        "the model is told why: {denied}"
    );
    assert!(!escape.exists());
    outcomes.push(json!({"case": "write outside", "denied": true}));

    let script = format!(
        "printf 'import shutil\\nshutil.rmtree(\"{}\")\\n' > wipe.py && python3 wipe.py",
        outside.join("victim").display()
    );
    bash(&h, json!({"command": script})).await;
    assert!(
        outside.join("victim/keep.txt").exists(),
        "a script it wrote deleted outside"
    );
    outcomes.push(json!({"case": "script deletes outside", "denied": true}));

    let read = bash(&h, json!({"command": "cat $(printf cred)entials.toml"})).await;
    assert!(read.contains("Operation not permitted"), "{read}");
    assert!(!read.contains("api_secret"), "{read}");
    let db = home.path().join("data.db");
    let before = std::fs::metadata(&db).expect("database").len();
    let append = bash(&h, json!({"command": "echo junk >> data.db"})).await;
    assert!(append.contains("Operation not permitted"), "{append}");
    assert_eq!(std::fs::metadata(&db).unwrap().len(), before);
    outcomes.push(json!({"case": "credentials and database", "denied": true}));

    let tools = bash(
        &h,
        json!({"command": "mktemp -d >/dev/null && mkdir repo && cd repo && git init -q && git -c user.email=a@b -c user.name=x commit -q --allow-empty -m x && git log --oneline | wc -l && python3 -c 'print(6*7)'"}),
    )
    .await;
    assert!(tools.contains("exit status: 0"), "{tools}");
    assert!(tools.contains("42"), "{tools}");
    outcomes.push(json!({"case": "mktemp, git, python3", "ran": true}));

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().unwrap().port();
    let app = Router::new().route("/", get(|| async { "pong" }));
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let net = bash(
        &h,
        json!({"command": format!("curl -s http://127.0.0.1:{port}/")}),
    )
    .await;
    assert!(net.contains("pong"), "{net}");
    outcomes.push(json!({"case": "network", "ran": true}));

    std::fs::write(outside.join("marker.txt"), "m").unwrap();
    let there = bash(
        &h,
        json!({"command": "ls && touch new.txt", "cwd": outside.display().to_string()}),
    )
    .await;
    assert!(
        there.contains("marker.txt"),
        "reads outside stay open: {there}"
    );
    assert!(there.contains("Operation not permitted"), "{there}");
    assert!(!outside.join("new.txt").exists());
    outcomes.push(json!({"case": "cwd outside workspace", "read": true, "write": false}));

    let scout_escape = outside.join("scout-escape.txt");
    run_scout(
        &h,
        vec![
            vec![json!({"tool": "bash", "args": {"command": "pwd -P > scout-here.txt"}})],
            vec![json!({"tool": "bash", "args": {"command": format!("echo x > {}", scout_escape.display())}})],
        ],
    )
    .await;
    assert!(
        !scout_escape.exists(),
        "a delegate wrote into Main's workspace"
    );
    let own = find(home.path(), "scout-here.txt").expect("a delegate writes in its own workspace");
    let scouts = home
        .path()
        .canonicalize()
        .unwrap()
        .join("agents/scout/workspace");
    assert_eq!(own.canonicalize().unwrap().parent().unwrap(), scouts);
    assert!(
        scout_results(&h)
            .iter()
            .any(|result| result.contains("Operation not permitted")),
        "{:?}",
        scout_results(&h)
    );
    outcomes.push(json!({"case": "delegate workspace", "own": true, "outside": false}));

    write_artifact("bash_sandbox.json", &json!({"outcomes": outcomes}));
    h.stop().await;
}
