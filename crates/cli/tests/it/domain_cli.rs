//! `rushdino skills`, `config` and `runs` drive the running server with signed
//! requests. Writes the transcript to `$CARGO_TARGET_TMPDIR/domain_cli.json`.
//!
//! Failure modes this guards:
//! - a command sends unsigned requests, so an HMAC server answers 401;
//! - `--json` prints something other than the server's JSON;
//! - an install or remove does not reach the server, or sends keys it ignores;
//! - `skills install` drops instructions piped on stdin;
//! - `config set` patches the wrong key or stores a JSON value as text;
//! - a server error exits zero;
//! - a teammate starts a Run, which only Main does.
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
    sync::Arc,
};

use rushdino_common::{db, init, AppConfig, CredentialsConfig};
use serde_json::{json, Value};

const SECRET: &str = "domain-cli-secret";

struct Call {
    code: i32,
    stdout: String,
    stderr: String,
}

impl Call {
    fn json(&self) -> Value {
        serde_json::from_str(&self.stdout).expect("JSON stdout")
    }

    fn record(&self, args: &[&str]) -> Value {
        json!({ "args": args, "exit": self.code, "stdout": self.stdout, "stderr": self.stderr })
    }
}

async fn rushdino(home: &Path, args: &[&str], stdin: Option<&str>) -> Call {
    let home = home.to_path_buf();
    let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    let stdin = stdin.map(str::to_owned);
    tokio::task::spawn_blocking(move || run(&home, &args, stdin))
        .await
        .expect("run rushdino")
}

fn run(home: &Path, args: &[String], stdin: Option<String>) -> Call {
    run_as(home, args, stdin, None)
}

/// Runs the CLI as an agent's shell would, with the caller token the server issued it.
fn run_as(home: &Path, args: &[String], stdin: Option<String>, token: Option<&str>) -> Call {
    let mut command = Command::new(env!("CARGO_BIN_EXE_rushdino"));
    command.env_remove(rushdino_agent::caller_tokens::CALLER_TOKEN_ENV);
    if let Some(token) = token {
        command.env(rushdino_agent::caller_tokens::CALLER_TOKEN_ENV, token);
    }
    let mut child = command
        .env("RUSHDINO_HOME", home)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn rushdino");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(stdin.unwrap_or_default().as_bytes())
        .expect("write stdin");
    let output = child.wait_with_output().expect("wait rushdino");
    Call {
        code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

#[tokio::test]
async fn domain_commands_drive_skills_config_and_runs() {
    let home = tempfile::tempdir().expect("temp home");
    let home = home.path();
    init::ensure_rushdino_dir_at(home).expect("create home");
    let port = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("free port");
        listener.local_addr().expect("addr").port()
    };
    // A Run needs a provider to be admitted; this one is never called.
    let setup = run(
        home,
        &[
            "configure",
            "--provider",
            "openai",
            "--model",
            "unused",
            "--base-url",
            "http://127.0.0.1:9/v1",
            "--api-key-stdin",
        ]
        .map(str::to_owned),
        Some("fixture-key".into()),
    );
    assert_eq!(setup.code, 0, "{}", setup.stderr);
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    config.host = "127.0.0.1".to_owned();
    config.port = port;
    config.data_dir = home.to_path_buf();
    config.db_path = home.join("data.db");
    config
        .save_to_path(&home.join("config.toml"))
        .expect("save config");
    let mut credentials = CredentialsConfig::load_from_path(&home.join("credentials.toml"))
        .expect("load fixture credentials");
    credentials.api_secret = Some(SECRET.to_owned());
    credentials
        .save_to_path(&home.join("credentials.toml"))
        .expect("save credentials");
    let pool = Arc::new(
        db::open_and_migrate(&config.db_path)
            .await
            .expect("open db"),
    );
    let (app, state) = rushdino_server::build_app_with_state(
        Arc::new(config),
        Arc::new(credentials),
        home.join("config.toml"),
        home.join("credentials.toml"),
        pool,
    )
    .await
    .expect("build server");
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .expect("bind server port");
    tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
    let base = format!("http://127.0.0.1:{port}");
    let unsigned = reqwest::get(format!("{base}/api/config"))
        .await
        .expect("unsigned request")
        .status();
    assert_eq!(unsigned, 401, "the server must require a signature");

    let mut transcript = Vec::new();
    macro_rules! call {
        ($args:expr) => {
            call!($args, None)
        };
        ($args:expr, $stdin:expr) => {{
            let args: &[&str] = $args;
            let call = rushdino(home, args, $stdin).await;
            transcript.push(call.record(args));
            assert_eq!(call.code, 0, "{args:?}: {}", call.stderr);
            call
        }};
    }

    let start_args = ["run", "start", "--message", "Check the folder"];
    let admitted = rushdino(home, &start_args, None).await;
    transcript.push(admitted.record(&start_args));
    assert_eq!(admitted.code, 6, "{} {}", admitted.stdout, admitted.stderr);
    let started = admitted.json();
    assert_eq!(started["status"], "accepted", "{started}");
    assert!(started["data"]["run"]["id"].is_string(), "{started}");
    call!(
        &[
            "skills",
            "install",
            "--name",
            "cli-check",
            "--description",
            "Checks the CLI",
            "--tools",
            "bash,read"
        ],
        Some("Run the check, then report.\n")
    );
    let skill = call!(&["skills", "get", "cli-check", "--json"]).json();
    assert_eq!(skill["description"], "Checks the CLI", "{skill}");
    assert!(
        skill["instructions"]
            .as_str()
            .is_some_and(|text| text.contains("Run the check")),
        "{skill}"
    );
    let shown = call!(&["skills", "get", "cli-check"]);
    assert!(shown.stdout.contains("Run the check"), "{}", shown.stdout);
    call!(&["skills", "remove", "cli-check"]);
    let removed = rushdino(home, &["skills", "get", "cli-check"], None).await;
    assert_ne!(removed.code, 0, "{}", removed.stdout);

    let before = call!(&["config", "get", "agent.tool_evaluation"]).stdout;
    let flipped = if before.trim() == "true" {
        "false"
    } else {
        "true"
    };
    call!(&["config", "set", "agent.tool_evaluation", flipped]);
    let after = call!(&["config", "get", "agent.tool_evaluation"]).stdout;
    assert_eq!(after.trim(), flipped, "config set stored {after:?}");
    let port_text = call!(&["config", "get", "port"]).stdout;
    assert_eq!(port_text.trim(), port.to_string());
    let unknown = rushdino(home, &["config", "get", "agent.no_such_key"], None).await;
    assert_ne!(unknown.code, 0, "{}", unknown.stdout);

    let runs = call!(&["runs", "list", "--state", "completed", "--json"]).json();
    assert!(runs["items"].is_array(), "{runs}");
    let missing_args = ["run", "get", "--id", "no-such-run"];
    let missing = rushdino(home, &missing_args, None).await;
    transcript.push(missing.record(&missing_args));
    assert_eq!(missing.code, 4, "{}", missing.stdout);
    crate::support::assert_error(&missing.json(), "not_found");

    // Recall reaches the same routes the app uses.
    std::fs::write(
        home.join("MEMORY.md"),
        "# Preferences\nThe user drinks oolong tea.\n",
    )
    .expect("memory file");
    let recalled = call!(&["memory", "search", "oolong", "--json"]);
    assert!(recalled.stdout.contains("oolong"), "{}", recalled.stdout);
    let history = call!(&["session", "search", "price", "--json"]).json();
    assert!(history.is_object() || history.is_array(), "{history}");
    call!(&[
        "agent",
        "create",
        "--name",
        "probe",
        "--description",
        "probe",
        "--tools",
        "read, bash",
        "--json"
    ]);
    call!(&[
        "agent",
        "create",
        "--name",
        "sender",
        "--description",
        "sender",
        "--tools",
        "read, bash",
        "--json"
    ]);
    // The tokens the server issues an agent's `bash` command (ADR 0061).
    let issue = |caller: rushdino_agent::caller::Caller| {
        state
            .runtime
            .caller_tokens()
            .issue(caller, std::time::Duration::from_secs(600))
    };
    let sender = |depth: u8| rushdino_agent::caller::Caller {
        actor: "sender".to_owned(),
        conversation: Some("desktop".to_owned()),
        depth,
        ..Default::default()
    };
    // `agent get` reads SQLite `bots` for both peer bots and `main`.
    let got_probe = call!(&["agent", "get", "probe", "--json"]).json();
    assert_eq!(got_probe["id"], "probe", "{got_probe}");
    assert_eq!(got_probe["description"], "probe", "{got_probe}");
    let got_main = call!(&["agent", "get", "main", "--json"]).json();
    assert_eq!(got_main["id"], "main", "{got_main}");
    // From a teammate's shell, `agent handoff` sends through the agent route (ADR 0045).
    let sender_token = issue(sender(0));
    let caller = sender_token.secret().to_owned();
    let handoff = [
        "agent",
        "handoff",
        "--from",
        "sender",
        "--to",
        "probe",
        "--message",
        "Rows are clean.",
        "--json",
    ]
    .map(str::to_owned);
    let home_path = home.to_path_buf();
    let sent =
        tokio::task::spawn_blocking(move || run_as(&home_path, &handoff, None, Some(&caller)))
            .await
            .expect("run rushdino");
    assert_eq!(sent.code, 0, "{}", sent.stderr);
    assert!(sent.stdout.contains("probe"), "{}", sent.stdout);
    let pool = rushdino_common::db::init_pool(&home.join("data.db"))
        .await
        .expect("open pool");
    let (from, to, content): (String, String, String) =
        sqlx::query_as("SELECT from_agent, to_agent, content FROM agent_messages WHERE to_agent = 'probe'")
            .fetch_one(&pool)
            .await
            .expect("sent message");
    assert_eq!(
        (from.as_str(), to.as_str(), content.as_str()),
        ("sender", "probe", "Rows are clean.")
    );
    pool.close().await;
    let deleted = call!(&["agent", "delete", "probe", "--json"]).json();
    assert_eq!(deleted["deleted"], true, "{deleted}");
    let deleted_sender = call!(&["agent", "delete", "sender", "--json"]).json();
    assert_eq!(deleted_sender["deleted"], true, "{deleted_sender}");
    let agents = call!(&["agent", "list", "--json"]).json();
    assert!(
        !agents["items"]
            .as_array()
            .is_some_and(|items| items.iter().any(|agent| agent["id"] == "probe")),
        "{agents}"
    );
    // An agent's CLI call is narrowed to what its role may do (ADR 0053): only Main starts a Run.
    let teammate = sender_token.secret().to_owned();
    let home_path = home.to_path_buf();
    let refused = tokio::task::spawn_blocking(move || {
        let args = ["run", "start", "--message", "Hello"].map(str::to_owned);
        run_as(&home_path, &args, None, Some(&teammate))
    })
    .await
    .expect("run rushdino");
    assert_ne!(refused.code, 0, "{} {}", refused.stdout, refused.stderr);

    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("domain_cli.json");
    std::fs::write(&path, serde_json::to_string_pretty(&transcript).unwrap())
        .expect("write artifact");
}
