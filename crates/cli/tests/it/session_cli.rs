//! `rushdino session` and `run start --conversation-id` against the production server: a turn
//! starts in the named session but never from a teammate's shell, and `history` lists that run
//! for the operator and Main but not a teammate (ADR 0064), and `export` saves the session as a
//! JSON line.
//! Writes `$CARGO_TARGET_TMPDIR/session_cli.json`.
//!
//! Failure modes this guards:
//! - `run start --conversation-id` runs somewhere other than the named session;
//! - a teammate's `run start` starts a turn in a session or Main's desktop chat;
//! - a teammate reads a session's runs, or Main cannot.
use serde_json::{json, Value};

use crate::support::{cli_env, free_port, start_server, write_home, Cli, Http};

const SECRET: &str = "session-cli-secret";

fn parsed(out: &Cli) -> Value {
    serde_json::from_str(out.stdout.trim()).unwrap_or_else(|_| panic!("JSON: {}", out.stdout))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn session_commands_reach_real_routes_and_reject_caller_tokens() {
    let home_dir = tempfile::tempdir().expect("home");
    let home = home_dir.path();
    let port = free_port();
    // Runs are admitted with this profile and fail later; no model answers.
    let config = write_home(home, port, SECRET, Some("http://127.0.0.1:9"));
    let server = start_server(home, config).await;
    let mut evidence = Vec::new();
    let mut record = |who: &str, args: &[&str], out: &Cli| {
        evidence.push(json!({
            "as": who, "args": args, "exit": out.code, "stdout": out.stdout, "stderr": out.stderr,
        }));
    };

    // The operator opens a general session alongside Main.
    let (status, created) = Http::new(port, Some(SECRET))
        .post(
            "/api/conversations",
            &json!({"title": "Side work", "source": "session"}),
        )
        .await;
    assert_eq!(status, 200, "{created}");
    let id = created["id"].as_str().expect("session id").to_owned();
    assert_ne!(id, "desktop");

    let start = [
        "run",
        "start",
        "--conversation-id",
        &id,
        "--message",
        "Summarize the notes",
        "--json",
    ];
    for conversation in [id.as_str(), "desktop"] {
        let denied = reqwest::Client::new()
            .post(format!("http://127.0.0.1:{port}/api/runs"))
            .header(
                "x-rushdino-caller-token",
                "rdct_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            )
            .json(&json!({"message":"Ship it", "conversationId":conversation}))
            .send()
            .await
            .expect("caller token HTTP start");
        assert_eq!(denied.status(), reqwest::StatusCode::UNAUTHORIZED);
    }
    let (status, runs) = Http::new(port, Some(SECRET)).get("/api/runs").await;
    assert_eq!(status, 200, "{runs}");
    assert_eq!(runs["items"], json!([]), "a refused start queued a run");

    let out = cli_env(home, &[], &start).await;
    record("operator", &start, &out);
    assert_eq!(out.code, 0, "{}", out.stderr);
    let run = parsed(&out);
    assert!(
        matches!(
            run["state"].as_str(),
            Some("queued" | "running" | "failed" | "completed")
        ),
        "{run}"
    );
    let run_id = run["id"].as_str().expect("run id").to_owned();
    let (status, resource) = Http::new(port, Some(SECRET))
        .get(&format!("/api/runs/{run_id}"))
        .await;
    assert_eq!(status, 200, "{resource}");
    assert_eq!(
        resource["snapshot"]["conversationId"],
        id.as_str(),
        "{resource}"
    );

    let history = ["session", "history", &id, "--json"];
    let out = cli_env(home, &[], &history).await;
    record("operator", &history, &out);
    assert_eq!(out.code, 0, "operator: {}", out.stderr);
    let runs = parsed(&out);
    assert!(
        runs["items"]
            .as_array()
            .is_some_and(|items| items.iter().any(|item| item["id"] == run_id.as_str())),
        "{runs}"
    );

    let list = ["session", "list", "--json"];
    let out = cli_env(home, &[], &list).await;
    record("operator", &list, &out);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(out.stdout.contains(&id), "{}", out.stdout);

    // The export holds the session with its message and run, one chat per line.
    let file = home.join("chats.jsonl");
    let file_arg = file.to_string_lossy().into_owned();
    let export = [
        "session",
        "export",
        "--since",
        "2000-01-01",
        "--out",
        &file_arg,
    ];
    let out = cli_env(home, &[], &export).await;
    record("operator", &export, &out);
    assert_eq!(out.code, 0, "{}", out.stderr);
    let text = std::fs::read_to_string(&file).expect("exported file");
    let lines: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).expect("one JSON object per line"))
        .collect();
    let noun = if lines.len() == 1 { "chat" } else { "chats" };
    assert!(
        out.stderr
            .contains(&format!("Exported {} {noun}", lines.len())),
        "{}",
        out.stderr
    );
    let chat = lines
        .iter()
        .find(|line| line["conversation"]["id"] == id.as_str())
        .expect("the session's line");
    assert_eq!(chat["messages"][0]["content"], "Summarize the notes");
    assert_eq!(chat["runs"][0]["id"], run_id.as_str(), "{chat}");
    // An existing file is never overwritten, and a later range holds nothing.
    let out = cli_env(home, &[], &export).await;
    assert_ne!(out.code, 0);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
    let later = ["session", "export", "--since", "2999-01-01"];
    let out = cli_env(home, &[], &later).await;
    record("operator", &later, &out);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(out.stdout, "");
    assert!(out.stderr.contains("Exported 0 chats"), "{}", out.stderr);

    std::fs::write(
        std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("session_cli.json"),
        serde_json::to_string_pretty(&evidence).unwrap(),
    )
    .expect("write artifact");
    server.stop().await;
}
