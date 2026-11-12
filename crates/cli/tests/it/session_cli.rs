//! `rushdino session` and `run start --conversation-id` against the production server: a turn
//! starts in the named session but never from a teammate's shell, `history` lists that run for the operator and Main but not a
//! teammate (ADR 0064), and the removed `message` and `spawn` actions name their replacements.
//! Writes `$CARGO_TARGET_TMPDIR/session_cli.json`.
//!
//! Failure modes this guards:
//! - `run start --conversation-id` runs somewhere other than the named session;
//! - a teammate's `run start` starts a turn in a session or Main's desktop chat;
//! - a teammate reads a session's runs, or Main cannot;
//! - `session message`, `session spawn`, `session create`, `session archive` or `session delete`
//!   exits zero, or a removed action with a replacement does not name it.
use std::time::Duration;

use rushdino_agent::caller::{Caller, Turn};
use serde_json::{json, Value};

use crate::support::{cli_env, free_port, start_server, write_home, Cli, Http};

const SECRET: &str = "session-cli-secret";

fn parsed(out: &Cli) -> Value {
    serde_json::from_str(out.stdout.trim()).unwrap_or_else(|_| panic!("JSON: {}", out.stdout))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn session_commands_reach_real_routes_with_their_tiers() {
    let home_dir = tempfile::tempdir().expect("home");
    let home = home_dir.path();
    let port = free_port();
    // Runs are admitted with this profile and fail later; no model answers.
    let config = write_home(home, port, SECRET, Some("http://127.0.0.1:9"));
    let server = start_server(home, config).await;
    let issue = |actor: &str| {
        server.state.runtime.caller_tokens().issue(
            Caller {
                actor: actor.into(),
                conversation: Some("desktop".into()),
                turn: if actor == "main" {
                    Turn::Main
                } else {
                    Turn::Agent
                },
                ..Default::default()
            },
            Duration::from_secs(600),
        )
    };
    let main_token = issue("main");
    let teammate_token = issue("specialist");
    let as_main = [("RUSHDINO_CALLER_TOKEN", main_token.secret())];
    let as_teammate = [("RUSHDINO_CALLER_TOKEN", teammate_token.secret())];
    let mut evidence = Vec::new();
    let mut record = |who: &str, args: &[&str], out: &Cli| {
        evidence.push(json!({
            "as": who, "args": args, "exit": out.code, "stdout": out.stdout, "stderr": out.stderr,
        }));
    };

    // Negative cases first: removed actions refuse, naming the replacement where there is one.
    for (args, replacement) in [
        (
            &["session", "message", "desktop", "hello", "--json"][..],
            "rushdino run start --conversation-id",
        ),
        (
            &["session", "spawn", "--agent", "scout", "--prompt", "hi"][..],
            "rushdino agent assign",
        ),
    ] {
        let out = cli_env(home, &[], args).await;
        record("operator", args, &out);
        assert_eq!(out.code, 1, "{args:?}: {}", out.stdout);
        assert!(
            out.stderr.contains("was removed") && out.stderr.contains(replacement),
            "{args:?}: {}",
            out.stderr
        );
    }
    for args in [
        &["session", "create", "--title", "Side work"][..],
        &["session", "archive", "desktop"][..],
        &["session", "delete", "desktop"][..],
    ] {
        let out = cli_env(home, &[], args).await;
        record("operator", args, &out);
        assert_ne!(out.code, 0, "{args:?} still runs: {}", out.stdout);
        assert!(
            out.stderr.contains("unrecognized subcommand"),
            "{}",
            out.stderr
        );
    }

    // A second general session besides Main's desktop chat, as the mobile app opens one.
    let (status, created) = Http::new(port, Some(SECRET))
        .post(
            "/api/conversations",
            &json!({"title": "Side work", "source": "mobile"}),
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
    ];
    // Negative first: a teammate's shell starts no turn in a session or Main's desktop chat.
    let in_desktop = ["run", "start", "--message", "Ship it"];
    for args in [&start[..], &in_desktop[..]] {
        let out = cli_env(home, &as_teammate, args).await;
        record("teammate", args, &out);
        assert_ne!(out.code, 0, "a teammate started a turn: {}", out.stdout);
        let refusal = out.envelope();
        assert_eq!(refusal["status"], "failed", "{refusal}");
        assert!(
            matches!(
                refusal["error"]["code"].as_str(),
                Some("unknown_command" | "turn_forbidden" | "capability_denied")
            ),
            "{refusal}"
        );
        assert!(refusal["error"]["recovery"].is_string(), "{refusal}");
    }
    for conversation in [id.as_str(), "desktop"] {
        let denied = reqwest::Client::new()
            .post(format!("http://127.0.0.1:{port}/api/runs"))
            .header(
                rushdino_agent::caller_tokens::CALLER_TOKEN_HEADER,
                teammate_token.secret(),
            )
            .json(&json!({"message":"Ship it", "conversationId":conversation}))
            .send()
            .await
            .expect("teammate HTTP start");
        assert!(
            !denied.status().is_success(),
            "teammate HTTP start admitted"
        );
        let denied: Value = denied.json().await.expect("refusal JSON");
        assert!(denied.to_string().contains("turn_forbidden"), "{denied}");
    }
    let (status, runs) = Http::new(port, Some(SECRET)).get("/api/runs").await;
    assert_eq!(status, 200, "{runs}");
    assert_eq!(runs["items"], json!([]), "a refused start queued a run");

    let out = cli_env(home, &[], &start).await;
    record("operator", &start, &out);
    assert_eq!(out.code, 6, "{}", out.stderr);
    let run = out.envelope();
    assert_eq!(run["status"], "accepted", "{run}");
    let run_id = run["data"]["run"]["id"]
        .as_str()
        .expect("run id")
        .to_owned();
    assert!(run["data"]["run"].get("conversationId").is_none(), "{run}");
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
    for (who, env) in [("operator", &[][..]), ("main", &as_main[..])] {
        let out = cli_env(home, env, &history).await;
        record(who, &history, &out);
        assert_eq!(out.code, 0, "{who}: {}", out.stderr);
        let runs = parsed(&out);
        assert!(
            runs["items"]
                .as_array()
                .is_some_and(|items| items.iter().any(|item| item["id"] == run_id.as_str())),
            "{who}: {runs}"
        );
    }
    let out = cli_env(home, &as_teammate, &history).await;
    record("teammate", &history, &out);
    assert_ne!(
        out.code, 0,
        "a teammate read a session's runs: {}",
        out.stdout
    );
    assert!(out.stderr.contains("operator_only"), "{}", out.stderr);

    // A teammate outside a Project neither lists nor opens the operator's general sessions; Main
    // does.
    let list = ["session", "list", "--json"];
    let out = cli_env(home, &as_teammate, &list).await;
    record("teammate", &list, &out);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(parsed(&out)["items"], json!([]), "{}", out.stdout);
    for session in ["desktop", id.as_str()] {
        let get = ["session", "get", session, "--json"];
        let out = cli_env(home, &as_teammate, &get).await;
        record("teammate", &get, &out);
        assert_ne!(out.code, 0, "a teammate opened {session}: {}", out.stdout);
        assert!(
            format!("{}{}", out.stdout, out.stderr).contains("not found"),
            "{} {}",
            out.stdout,
            out.stderr
        );
    }
    let out = cli_env(home, &as_main, &list).await;
    record("main", &list, &out);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(out.stdout.contains(&id), "{}", out.stdout);

    std::fs::write(
        std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("session_cli.json"),
        serde_json::to_string_pretty(&evidence).unwrap(),
    )
    .expect("write artifact");
    server.stop().await;
}
