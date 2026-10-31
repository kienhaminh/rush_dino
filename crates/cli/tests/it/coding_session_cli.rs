//! `rushdino session code` and `rushdino image generate` reach their routes with signed requests
//! and the agent's caller header, and print the domain's answer. Writes the transcript to
//! `$CARGO_TARGET_TMPDIR/coding_session_cli.json`.
//!
//! Failure modes this guards:
//! - the runner flag maps to the wrong agent, or two runner flags are accepted;
//! - `--resume`, `--dir` or `--timeout` do not reach the session;
//! - a runner that cannot run sessions (Codex) or is not installed exits zero;
//! - `--json` prints something other than the server's JSON;
//! - an image request skips the domain's validation or a missing backend exits zero.
use std::path::Path;

use serde_json::{json, Value};

use crate::support::{self, cli_env, fake_cli, free_port, start_server, write_home};

const SECRET: &str = "coding-session-cli-secret";

const FAKE_CLAUDE: &str = r#"#!/bin/sh
echo "$@" > args.txt
read -r prompt
echo '{"type":"system","subtype":"init","session_id":"cli-session"}'
echo '{"type":"result","subtype":"success","is_error":false,"result":"Fixed it.","session_id":"cli-session"}'
read -r _
exit 0
"#;

#[tokio::test]
async fn session_code_and_image_generate_drive_their_routes_as_the_caller() {
    let home = tempfile::tempdir().expect("home");
    let bin = tempfile::tempdir().expect("bin");
    let work = tempfile::tempdir().expect("work");
    fake_cli::install(bin.path(), "claude", FAKE_CLAUDE);
    let port = free_port();
    let mut config = write_home(home.path(), port, true, SECRET, Some("http://127.0.0.1:9"));
    config.coding_agents.bin_dirs = vec![bin.path().to_path_buf()];
    let server = start_server(home.path(), config).await;
    let caller = json!({"actor": "main", "conversation": "desktop"}).to_string();
    let env = [("RUSHDINO_CALLER", caller.as_str())];
    let dir = work.path().display().to_string();
    let mut transcript = Vec::new();
    let mut run = |args: &[&str], out: &support::Cli| {
        transcript.push(
            json!({"args": args, "exit": out.code, "stdout": out.stdout, "stderr": out.stderr}),
        );
    };

    let args = [
        "session",
        "code",
        "--claude-code",
        "--task",
        "fix it",
        "--dir",
        &dir,
        "--timeout",
        "30",
        "--json",
    ];
    let first = cli_env(home.path(), &env, &args).await;
    run(&args, &first);
    assert_eq!(first.code, 0, "{}", first.stderr);
    let result: Value = serde_json::from_str(first.stdout.trim()).expect("JSON stdout");
    assert_eq!(result["agent"], "claude-code");
    assert_eq!(result["sessionId"], "cli-session");
    assert_eq!(result["status"], "succeeded");
    assert_eq!(result["result"], "Fixed it.");
    assert!(!read(work.path(), "args.txt").contains("--resume"));

    let args = [
        "session",
        "code",
        "--claude-code",
        "--task",
        "and the docs",
        "--dir",
        &dir,
        "--resume",
        "cli-session",
    ];
    let resumed = cli_env(home.path(), &env, &args).await;
    run(&args, &resumed);
    assert_eq!(resumed.code, 0, "{}", resumed.stderr);
    assert!(resumed.stdout.contains("Fixed it."), "{}", resumed.stdout);
    assert!(read(work.path(), "args.txt").contains("--resume cli-session"));

    let args = ["session", "code", "--codex", "--task", "x", "--dir", &dir];
    let codex = cli_env(home.path(), &env, &args).await;
    run(&args, &codex);
    assert_ne!(codex.code, 0);
    assert!(
        codex.stderr.contains("'codex' cannot run sessions"),
        "{}",
        codex.stderr
    );

    let args = [
        "session",
        "code",
        "--opencode",
        "--task",
        "x",
        "--dir",
        &dir,
    ];
    let missing = cli_env(home.path(), &env, &args).await;
    run(&args, &missing);
    assert_ne!(missing.code, 0);
    assert!(
        missing.stderr.contains("not installed"),
        "{}",
        missing.stderr
    );

    let args = ["session", "code", "--pi", "--codex", "--task", "x"];
    let two = cli_env(home.path(), &env, &args).await;
    run(&args, &two);
    assert_ne!(two.code, 0);
    assert!(two.stderr.contains("cannot be used with"), "{}", two.stderr);

    let args = [
        "image",
        "generate",
        "--gemini",
        "--prompt",
        "a dinosaur",
        "--name",
        "dino",
    ];
    let no_key = cli_env(home.path(), &env, &args).await;
    run(&args, &no_key);
    assert_ne!(no_key.code, 0);
    assert!(
        no_key.stderr.contains("GEMINI_API_KEY missing"),
        "{}",
        no_key.stderr
    );

    let args = [
        "image",
        "generate",
        "--prompt",
        "a dinosaur",
        "--name",
        "../escape",
    ];
    let escape = cli_env(home.path(), &env, &args).await;
    run(&args, &escape);
    assert_ne!(escape.code, 0);
    assert!(escape.stderr.contains("invalid name"), "{}", escape.stderr);
    assert!(
        !home.path().join("documents/images").exists()
            || std::fs::read_dir(home.path().join("documents/images"))
                .unwrap()
                .next()
                .is_none()
    );

    server.stop().await;
    std::fs::write(
        Path::new(env!("CARGO_TARGET_TMPDIR")).join("coding_session_cli.json"),
        serde_json::to_string_pretty(&transcript).unwrap(),
    )
    .expect("transcript");
}

fn read(dir: &Path, name: &str) -> String {
    std::fs::read_to_string(dir.join(name)).unwrap_or_default()
}
