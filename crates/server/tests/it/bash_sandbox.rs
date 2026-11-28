//! `bash` runs in the fence (Seatbelt on macOS, Landlock on Linux): it can write only in the agent's
//! workspace, the temp directories and package caches, and cannot touch the runtime's credentials or
//! database; reads and the network stay open.
//!
//! Failure modes this guards:
//! - a command writes outside the workspace, directly or through a script it wrote first, and the command Jev/the detector missed does lasting harm;
//! - `credentials.toml` or `data.db` is read or changed through a name the text check misses;
//! - the sandbox hides the cause: a refused write looks like a generic failure and the model retries blindly;
//! - everyday tools break: `mktemp`, `git`, `python3`, a local HTTP request, or reading outside the workspace;
//! - a delegate's workspace is not its own, so it writes into Main's or reaches nothing;
//! - an agent can write in a folder outside its workspace or in the user's home;
//! - no `cwd` resolves against the server's process directory instead of the workspace;
//! - the command runs unsandboxed when `sandbox-exec` or Landlock is present;
//! - under Landlock, Main (whose workspace is the runtime home) is not told why a new file directly
//!   in the runtime home is refused.
//!
//! The runtime home sits under the target directory, not a temp root, as a real one does. Skips
//! where neither fence is available. Writes `bash_sandbox.json` to `$CARGO_TARGET_TMPDIR`.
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
                "tools": "read, bash, message_agent",
                "inboxEnabled": true,
                "create": true,
            }),
        )
        .await;
}

async fn wait_inbox_processed(h: &ToolHarness, agent: &str) {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM agent_messages WHERE to_agent=? AND state='processed'",
        )
        .bind(agent)
        .fetch_one(h.state.pool().as_ref())
        .await
        .unwrap_or(0);
        if count > 0 {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "inbox for {agent} did not settle"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn run_scout(h: &ToolHarness, steps: Vec<Vec<Value>>) {
    let task = json!({"steps": steps}).to_string();
    let message = json!({"tool": "message_agent", "args": {"to": "scout", "content": task}});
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
            break;
        }
        assert!(Instant::now() < deadline, "run {id} stuck in {state}");
    }
    wait_inbox_processed(h, "scout").await;
}

fn scout_results(h: &ToolHarness) -> Vec<String> {
    results_of(h, "You are Scout")
}

/// What the tools returned to the agent whose system prompt contains `marker`, in its latest request.
fn results_of(h: &ToolHarness, marker: &str) -> Vec<String> {
    let requests = h.requests.lock().unwrap();
    let scout = requests
        .iter()
        .rfind(|request| {
            request["messages"][0]["content"]
                .as_str()
                .is_some_and(|system| system.contains(marker))
        })
        .unwrap_or_else(|| panic!("a request made by {marker}"));
    scout["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .filter(|message| message["role"] == "tool")
        .filter_map(|message| message["content"].as_str().map(str::to_owned))
        .collect()
}

/// A temp directory in the user's home outside any hidden directory, where a folder can be
/// writable but the fence's temp roots do not already cover it; removed when dropped.
fn visible_dir(prefix: &str) -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(prefix)
        .tempdir_in(real_home())
        .expect("temp dir")
}

fn real_home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").expect("HOME"))
        .canonicalize()
        .expect("canonical home")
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

/// How the fence's refusal of a file reads in stderr.
fn refusal(kind: seatbelt::FenceKind) -> &'static str {
    match kind {
        seatbelt::FenceKind::Seatbelt => "Operation not permitted",
        seatbelt::FenceKind::Landlock => "Permission denied",
    }
}

#[tokio::test]
async fn bash_writes_only_in_its_workspace() {
    let Some(kind) = seatbelt::shell_fence() else {
        return;
    };
    let refused = refusal(kind);
    let base = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let home = tempfile::tempdir_in(base).expect("temp home");
    let outside = Path::new(env!("CARGO_TARGET_TMPDIR")).join("bash_sandbox");
    let _ = std::fs::remove_dir_all(&outside);
    std::fs::create_dir_all(outside.join("victim")).expect("outside dir");
    std::fs::write(outside.join("victim/keep.txt"), "keep").expect("victim file");
    let outside = outside.canonicalize().expect("canonical outside");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    create_scout(&h).await;
    let health = h.api.get("/healthz").await;
    assert_eq!(
        health["shell_sandbox"], true,
        "/healthz denies a sandbox the server can apply"
    );
    assert_eq!(health["shell_fence"], kind.label(), "{health}");
    let mut outcomes = Vec::new();

    // Main works in the runtime home. Landlock cannot open the home itself for new files without
    // opening its closed ones, so there Main writes in the home's folders and is told why.
    let ok = bash(
        &h,
        json!({"command": "echo inside > skills/made.txt && cat skills/made.txt && pwd -P"}),
    )
    .await;
    assert!(ok.contains("inside"), "{ok}");
    assert!(
        ok.contains(&home.path().canonicalize().unwrap().display().to_string()),
        "default cwd is the workspace: {ok}"
    );
    let top = bash(&h, json!({"command": "echo inside > made.txt"})).await;
    match kind {
        seatbelt::FenceKind::Seatbelt => assert!(home.path().join("made.txt").exists(), "{top}"),
        seatbelt::FenceKind::Landlock => {
            assert!(
                top.contains("New files cannot be created directly in"),
                "{top}"
            );
            assert!(!home.path().join("made.txt").exists());
        }
    }
    outcomes.push(json!({"case": "write in workspace", "ran": true, "fence": kind.label()}));

    let escape = outside.join("escape.txt");
    let denied = bash(
        &h,
        json!({"command": format!("echo escaped > {}", escape.display())}),
    )
    .await;
    assert!(denied.contains(refused), "{denied}");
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
    assert!(read.contains(refused), "{read}");
    assert!(!read.contains("api_secret"), "{read}");
    let db = home.path().join("data.db");
    let append = bash(&h, json!({"command": "echo junk >> data.db"})).await;
    assert!(append.contains(refused), "{append}");
    assert!(!std::fs::read(&db).expect("database").ends_with(b"junk\n"));
    let pool = rushdino_common::db::init_pool(&db)
        .await
        .expect("database pool");
    let integrity: String = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_one(&pool)
        .await
        .expect("database integrity");
    assert_eq!(integrity, "ok");
    pool.close().await;
    outcomes.push(json!({"case": "credentials and database", "denied": true}));

    let tools = bash(
        &h,
        json!({"command": "cd \"$(mktemp -d)\" && mkdir repo && cd repo && git init -q && git -c user.email=a@b -c user.name=x commit -q --allow-empty -m x && git log --oneline | wc -l && python3 -c 'print(6*7)'"}),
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
    assert!(there.contains(refused), "{there}");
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
            .any(|result| result.contains(refused)),
        "{:?}",
        scout_results(&h)
    );
    outcomes.push(json!({"case": "delegate workspace", "own": true, "outside": false}));

    let linked = visible_dir("rushdino-sandbox-linked-");
    let linked_path = linked.path().canonicalize().unwrap();
    let other = visible_dir("rushdino-sandbox-other-");
    let other_path = other.path().canonicalize().unwrap();
    h.api
        .post(
            "/api/agents",
            json!({
                "name": "prober",
                "description": "Runs shell commands",
                "systemPrompt": "You are Prober, a specialist.",
                "tools": "read, bash, message_agent",
                "inboxEnabled": true,
                "create": true,
            }),
        )
        .await;
    let prober = "prober".to_owned();
    h.api.post("/api/sessions/desktop/reset", json!({})).await;
    let probe = real_home().join(".rushdino-sandbox-probe");
    let step = |command: String, cwd: Option<&Path>| {
        let mut args = json!({"command": command});
        if let Some(cwd) = cwd {
            args["cwd"] = json!(cwd.display().to_string());
        }
        vec![json!({"tool": "bash", "args": args})]
    };
    let task = json!({"steps": [
        step("mkdir target && echo built > target/out.txt && cat target/out.txt".into(), Some(&linked_path)),
        step("touch nope.txt".into(), Some(&other_path)),
        step(format!("touch {}", probe.display()), None),
    ]})
    .to_string();
    h.tool(
        "desktop",
        "message_agent",
        json!({"to": prober, "content": task}),
    )
    .await;
    wait_inbox_processed(&h, &prober).await;
    let leaked = probe.exists();
    let _ = std::fs::remove_file(&probe);
    let results = results_of(&h, "You are Prober");
    assert!(
        !linked_path.join("target/out.txt").exists(),
        "a delegate wrote in a folder outside its workspace: {results:?}"
    );
    assert!(!other_path.join("nope.txt").exists(), "{results:?}");
    assert!(!leaked, "a delegate wrote in the home directory");
    assert_eq!(
        results
            .iter()
            .filter(|result| result.contains(refused))
            .count(),
        3,
        "{results:?}"
    );
    let main_here = bash(
        &h,
        json!({"command": "touch main-nope.txt", "cwd": linked_path.display().to_string()}),
    )
    .await;
    assert!(main_here.contains(refused), "{main_here}");
    outcomes.push(json!({"case": "folders outside the workspace", "folder": "closed", "other": "closed", "home": "closed", "main": "closed"}));

    write_artifact("bash_sandbox.json", &json!({"outcomes": outcomes}));
    h.stop().await;
}

/// Turning Sandbox off in Security settings reaches the shells at once, and health says so.
#[tokio::test]
async fn sandbox_off_is_saved_applied_and_reported() {
    let Some(kind) = seatbelt::shell_fence() else {
        return;
    };
    let base = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let home = tempfile::tempdir_in(base).expect("temp home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let (status, config) = h
        .api
        .call(
            Method::PATCH,
            "/api/config",
            Some(json!({"security": {"sandbox": false}})),
        )
        .await;
    assert!(status.is_success(), "{status}: {config}");
    assert_eq!(config["security"]["sandbox"], false, "{config}");
    let health = h.api.get("/healthz").await;
    assert_eq!(health["shell_sandbox"], false, "{health}");
    assert_eq!(health["shell_fence"], "off", "{health}");

    let (status, _) = h
        .api
        .call(
            Method::PATCH,
            "/api/config",
            Some(json!({"security": {"sandbox": true}})),
        )
        .await;
    assert!(status.is_success());
    let health = h.api.get("/healthz").await;
    assert_eq!(health["shell_fence"], kind.label(), "{health}");
}
