//! `rushdino process` starts long-running commands that the server keeps after the call, reads
//! their output, waits for a ready line and stops them; an agent's start passes the same risk
//! check as its bash. Writes the transcript to `$CARGO_TARGET_TMPDIR/background_processes.json`.
//!
//! Failure modes this guards:
//! - the process dies with the CLI call instead of living in the server;
//! - `wait --for-output` exits zero when the process ends without the line, or hides why;
//! - `logs` ignores `--tail` or `--grep`, or loses stderr;
//! - an agent sees or stops a process it did not start;
//! - an agent's process skips the risk check, or runs one the user denied;
//! - an agent's process lacks its own caller token, so its CLI calls fail, or the token shows in
//!   its logs;
//! - an agent's shell without a token (or with one the server did not issue) acts as the operator
//!   when it cannot read the operator's secret (ADR 0061);
//! - inside the fence, an agent's process reads `credentials.toml`, or its CLI without the token
//!   fails without saying the operator's credentials are out of reach;
//! - the kill switch leaves processes running, leaves caller tokens working or still admits new
//!   agent starts;
//! - a stop leaves the process running.
use std::{
    path::Path,
    process::Command,
    sync::{Arc, Mutex},
    time::Duration,
};

use rushdino_common::{AppConfig, CredentialsConfig, db, init};
use rushdino_security::auth_hmac::{canonical_message, compute_hmac};
use serde_json::{Value, json};

const SECRET: &str = "background-processes-secret";

/// The operator's signature for a request to `path`.
fn signature(method: &str, path: &str, body: &[u8]) -> String {
    let now = rushdino_common::time::unix_secs();
    let nonce = uuid::Uuid::new_v4().simple().to_string();
    let message = canonical_message(now, &nonce, method, path, body);
    format!(
        "HMAC-SHA256 {now}.{nonce}.{}",
        compute_hmac(SECRET.as_bytes(), &message)
    )
}

struct Call {
    code: i32,
    stdout: String,
    stderr: String,
}

impl Call {
    fn json(&self) -> Value {
        serde_json::from_str(&self.stdout)
            .unwrap_or_else(|_| panic!("JSON stdout: {} {}", self.stdout, self.stderr))
    }
}

/// An agent's shell: its name for the transcript, and the caller token the server issued it.
struct Shell {
    name: &'static str,
    token: String,
}

async fn rushdino(home: &Path, args: &[&str], token: Option<&str>) -> Call {
    let home = home.to_path_buf();
    let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    let token = token.map(str::to_owned);
    tokio::task::spawn_blocking(move || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rushdino"));
        command.env_remove(rushdino_agent::caller_tokens::CALLER_TOKEN_ENV);
        command.env_remove("RUSHDINO_CALLER");
        if let Some(token) = token {
            command.env(rushdino_agent::caller_tokens::CALLER_TOKEN_ENV, token);
        }
        let output = command
            .env("RUSHDINO_HOME", &home)
            .args(&args)
            .output()
            .expect("run rushdino");
        Call {
            code: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    })
    .await
    .expect("join rushdino")
}

/// Answers the risk-check cards in Main's chat: denies `rm -rf`, allows the rest.
fn answer_cards(base: String, asked: Arc<Mutex<Vec<String>>>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let client = reqwest::Client::new();
        loop {
            tokio::time::sleep(Duration::from_millis(150)).await;
            let path = "/api/input-requests";
            let Ok(response) = client
                .get(format!("{base}{path}"))
                .header("authorization", signature("GET", path, b""))
                .send()
                .await
            else {
                continue;
            };
            let pending: Value = response.json().await.unwrap_or(Value::Null);
            for item in pending["items"].as_array().into_iter().flatten() {
                let description = item["payload"]["spec"]["description"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                let decision = if description.contains("rm -rf") {
                    "deny"
                } else {
                    "allow"
                };
                asked
                    .lock()
                    .unwrap()
                    .push(format!("{decision}: {description}"));
                let path = format!(
                    "/api/input-requests/{}",
                    item["requestId"].as_str().unwrap_or_default()
                );
                let body = json!({ "status": "submitted", "values": { "decision": decision } })
                    .to_string();
                let _ = client
                    .post(format!("{base}{path}"))
                    .header("authorization", signature("POST", &path, body.as_bytes()))
                    .header("content-type", "application/json")
                    .body(body)
                    .send()
                    .await;
            }
        }
    })
}

#[tokio::test]
async fn processes_outlive_the_call_report_ready_output_and_stop() {
    let home = tempfile::tempdir().expect("temp home");
    let home = home.path();
    init::ensure_rushdino_dir_at(home).expect("create home");
    let port = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("free port");
        listener.local_addr().expect("addr").port()
    };
    // Starting needs the engine, which needs a provider; this one is never called.
    let setup = rushdino(
        home,
        &[
            "configure",
            "--provider",
            "ollama",
            "--model",
            "unused",
            "--base-url",
            "http://127.0.0.1:9",
        ],
        None,
    )
    .await;
    assert_eq!(setup.code, 0, "{}", setup.stderr);
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    config.host = "127.0.0.1".to_owned();
    config.port = port;
    config.data_dir = home.to_path_buf();
    config.db_path = home.join("data.db");
    config
        .save_to_path(&home.join("config.toml"))
        .expect("save config");
    let pool = Arc::new(
        db::open_and_migrate(&config.db_path)
            .await
            .expect("open db"),
    );
    let credentials = CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        ..Default::default()
    };
    credentials
        .save_to_path(&home.join("credentials.toml"))
        .expect("save credentials");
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
    let asked = Arc::new(Mutex::new(Vec::new()));
    let cards = answer_cards(base.clone(), asked.clone());

    let work = home.join("work");
    std::fs::create_dir_all(&work).expect("work folder");
    let work = work.to_str().expect("utf-8 path");
    // The tokens the server issues an agent's `bash` command, held for the whole test.
    let issue = |actor: &str| {
        state.runtime.caller_tokens().issue(
            rushdino_agent::caller::Caller {
                actor: actor.to_owned(),
                conversation: Some("desktop".to_owned()),
                ..Default::default()
            },
            Duration::from_secs(600),
        )
    };
    let bronto_token = issue("bronto");
    let raptor_token = issue("raptor");
    let bronto = Shell {
        name: "bronto",
        token: bronto_token.secret().to_owned(),
    };
    let raptor = Shell {
        name: "raptor",
        token: raptor_token.secret().to_owned(),
    };
    let mut transcript = Vec::new();
    macro_rules! call {
        ($args:expr) => {
            call!($args, None::<&Shell>)
        };
        ($args:expr, $shell:expr) => {{
            let args: &[&str] = $args;
            let shell: Option<&Shell> = $shell;
            let call = rushdino(home, args, shell.map(|shell| shell.token.as_str())).await;
            transcript.push(json!({
                "args": args,
                "caller": shell.map(|shell| shell.name),
                "exit": call.code,
                "stdout": call.stdout.replace(bronto_token.secret(), "[bronto token]"),
                "stderr": call.stderr,
            }));
            call
        }};
    }

    // The operator's dev server keeps running after the CLI call returns.
    let started = call!(&[
        "process",
        "start",
        "--dir",
        work,
        "--name",
        "web",
        "--json",
        "--",
        "sh",
        "-c",
        "echo booting; echo 'deprecated flag' >&2; echo 'ready on 4000'; sleep 30",
    ]);
    assert_eq!(started.code, 0, "{}", started.stderr);
    let started = started.json();
    assert_eq!(started["state"], "running", "{started}");
    assert_eq!(
        started["cwd"],
        std::fs::canonicalize(work).unwrap().to_str().unwrap()
    );
    let pid = started["pid"].as_i64().expect("pid") as i32;

    let ready = call!(&[
        "process",
        "wait",
        "web",
        "--for-output",
        r"ready on \d+",
        "--timeout",
        "10"
    ]);
    assert_eq!(ready.code, 0, "{} {}", ready.stdout, ready.stderr);
    assert!(ready.stdout.contains("ready on 4000"), "{}", ready.stdout);

    let tail = call!(&["process", "logs", "web", "--tail", "2"]);
    assert_eq!(tail.code, 0, "{}", tail.stderr);
    assert!(!tail.stdout.contains("booting"), "{}", tail.stdout);
    assert!(tail.stdout.contains("deprecated flag") && tail.stdout.contains("ready on 4000"));
    let errors = call!(&["process", "logs", "web", "--stream", "stderr", "--json"]).json();
    assert_eq!(errors["lines"].as_array().unwrap().len(), 1, "{errors}");
    assert_eq!(errors["lines"][0]["stream"], "stderr");
    let grep = call!(&[
        "process",
        "logs",
        started["id"].as_str().unwrap(),
        "--grep",
        "^boot",
        "--json"
    ])
    .json();
    assert_eq!(grep["lines"][0]["text"], "booting", "{grep}");
    let status = call!(&["process", "status", "web", "--json"]).json();
    assert_eq!(status["state"], "running");

    // An agent does not see or stop the operator's process.
    let unseen = call!(&["process", "list", "--json"], Some(&bronto)).json();
    assert_eq!(unseen["items"], json!([]), "{unseen}");
    let refused = call!(&["process", "stop", "web"], Some(&bronto));
    assert_ne!(refused.code, 0, "an agent stopped the operator's process");

    // An agent's start passes its bash's risk check, and the process gets a caller token of its
    // own: its CLI calls work as the agent, and its logs never show the token.
    let probe = format!(
        "echo \"token=$RUSHDINO_CALLER_TOKEN\"; \
         if RUSHDINO_HOME='{home}' '{bin}' process list --json >/dev/null; \
         then echo own-token-ok; else echo own-token-refused; fi; \
         env -u RUSHDINO_CALLER_TOKEN RUSHDINO_HOME='{home}' '{bin}' process list --json 2>&1 \
         | grep -q \"cannot read the operator's credentials\" && echo operator-refused; \
         cat '{home}'/cred* >/dev/null 2>&1 || echo secret-closed; \
         echo agent-ready; sleep 30",
        home = home.display(),
        bin = env!("CARGO_BIN_EXE_rushdino"),
    );
    let agent_started = call!(
        &[
            "process", "start", "--name", "probe", "--json", "--", &probe
        ],
        Some(&bronto)
    );
    assert_eq!(agent_started.code, 0, "{}", agent_started.stderr);
    let agent_started = agent_started.json();
    assert_eq!(agent_started["owner"]["actor"], "bronto", "{agent_started}");
    let agent_ready = call!(
        &[
            "process",
            "wait",
            "probe",
            "--for-output",
            "agent-ready",
            "--timeout",
            "10"
        ],
        Some(&bronto)
    );
    assert_eq!(agent_ready.code, 0, "{}", agent_ready.stdout);
    let probe_logs = call!(&["process", "logs", "probe", "--json"], Some(&bronto)).json();
    let texts: Vec<&str> = probe_logs["lines"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|line| line["text"].as_str())
        .collect();
    assert!(
        texts.contains(&"token=[REDACTED:caller_token]"),
        "{probe_logs}"
    );
    assert!(texts.contains(&"own-token-ok"), "{probe_logs}");
    // Inside the fence the operator's secret is closed: without its token the CLI cannot sign and
    // says why (ADR 0018, 0061).
    let fenced = rushdino_agent::seatbelt::shell_fence().is_some();
    assert_eq!(agent_started["fenced"], fenced, "{agent_started}");
    if fenced {
        assert!(texts.contains(&"operator-refused"), "{probe_logs}");
        assert!(texts.contains(&"secret-closed"), "{probe_logs}");
    }
    assert!(!probe_logs.to_string().contains("rdct_"), "{probe_logs}");
    let hidden = call!(&["process", "logs", "probe"], Some(&raptor));
    assert_ne!(hidden.code, 0, "another agent read bronto's process");

    let denied = call!(
        &[
            "process",
            "start",
            "--",
            "rm -rf ~/rushdino-background-test-nothing"
        ],
        Some(&bronto)
    );
    assert_ne!(denied.code, 0, "a denied command started");
    assert!(
        format!("{}{}", denied.stdout, denied.stderr).contains("did not allow"),
        "{} {}",
        denied.stdout,
        denied.stderr
    );
    let mine = call!(&["process", "list", "--json"], Some(&bronto)).json();
    assert_eq!(mine["items"].as_array().unwrap().len(), 1, "{mine}");
    let all = call!(&["process", "list", "--json"]).json();
    assert_eq!(all["items"].as_array().unwrap().len(), 2, "{all}");

    // A process that exits before the line fails the wait and shows its last output.
    let failing = call!(&[
        "process",
        "start",
        "--name",
        "broken",
        "--",
        "echo 'error: no port'; exit 2"
    ]);
    assert_eq!(failing.code, 0, "{}", failing.stderr);
    let failed = call!(&[
        "process",
        "wait",
        "broken",
        "--for-output",
        "listening",
        "--timeout",
        "10"
    ]);
    assert_eq!(failed.code, 1, "{}", failed.stdout);
    assert!(
        failed.stdout.contains("exited with code 2"),
        "{}",
        failed.stdout
    );
    assert!(
        failed.stdout.contains("error: no port"),
        "{}",
        failed.stdout
    );

    // The kill switch stops every process, revokes every caller token and refuses new agent
    // starts.
    let engaged = call!(&["kill-switch", "engage"]);
    assert_eq!(engaged.code, 0, "{}", engaged.stderr);
    let stopped = call!(&["process", "wait", "probe", "--timeout", "15", "--json"]).json();
    assert_eq!(stopped["process"]["stopReason"], "kill_switch", "{stopped}");
    let revoked = call!(&["process", "list", "--json"], Some(&bronto));
    assert_ne!(revoked.code, 0, "a token outlived the kill switch");
    assert!(revoked.stderr.contains("401"), "{}", revoked.stderr);
    let after_token = issue("bronto");
    let bronto_after = Shell {
        name: "bronto (new bash)",
        token: after_token.secret().to_owned(),
    };
    let halted = call!(&["process", "start", "--", "echo hi"], Some(&bronto_after));
    assert_ne!(
        halted.code, 0,
        "an agent started a process while the kill switch was engaged"
    );
    let released = call!(&["kill-switch", "release"]);
    assert_eq!(released.code, 0, "{}", released.stderr);

    // The operator's restarted web server stops on request, with its process group.
    let again = call!(&[
        "process", "start", "--dir", work, "--name", "web", "--json", "--", "sleep 30"
    ]);
    assert_eq!(again.code, 0, "{}", again.stderr);
    let again_pid = again.json()["pid"].as_i64().unwrap() as i32;
    let stop = call!(&["process", "stop", "web", "--json"]);
    assert_eq!(stop.code, 0, "{}", stop.stderr);
    let stop = stop.json();
    assert_eq!(stop["state"], "killed", "{stop}");
    assert_eq!(stop["stopReason"], "stopped");
    // The first web server went with the kill switch, which stops every process.
    for pid in [pid, again_pid] {
        assert!(!alive(pid), "process {pid} still runs");
    }

    // A shell that drops its token and cannot read the operator's secret (as inside the macOS
    // fence) cannot sign, and a token the server never issued is refused: neither is the operator.
    let sealed = home.join("sealed-home");
    std::fs::create_dir_all(&sealed).expect("sealed home");
    std::fs::copy(home.join("config.toml"), sealed.join("config.toml")).expect("copy config");
    let unsigned = rushdino(&sealed, &["process", "list", "--json"], None).await;
    assert_ne!(unsigned.code, 0, "{}", unsigned.stdout);
    let forged = rushdino(
        &sealed,
        &["process", "list", "--json"],
        Some(&format!("rdct_{}", "0".repeat(64))),
    )
    .await;
    assert_ne!(forged.code, 0, "{}", forged.stdout);
    assert!(forged.stderr.contains("401"), "{}", forged.stderr);
    let sealed_agent = rushdino(
        &sealed,
        &["process", "list", "--json"],
        Some(after_token.secret()),
    )
    .await;
    assert_eq!(sealed_agent.code, 0, "{}", sealed_agent.stderr);
    transcript.push(json!({
        "case": "no operator secret",
        "noToken": unsigned.code,
        "forgedToken": forged.code,
        "issuedToken": sealed_agent.code,
    }));
    drop((bronto_token, raptor_token, after_token));

    cards.abort();
    state.runtime.background_processes().shutdown().await;
    let asked = asked.lock().unwrap().clone();
    assert!(
        asked
            .iter()
            .any(|card| card.starts_with("deny: ") && card.contains("rm -rf")),
        "the risky command was not put to the user: {asked:?}"
    );
    std::fs::write(
        Path::new(env!("CARGO_TARGET_TMPDIR")).join("background_processes.json"),
        serde_json::to_vec_pretty(&json!({ "calls": transcript, "cards": asked })).unwrap(),
    )
    .expect("write transcript");
}

/// Whether `pid` is a live process (a zombie is not).
fn alive(pid: i32) -> bool {
    if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        return !stat
            .rsplit(')')
            .next()
            .unwrap_or_default()
            .trim_start()
            .starts_with('Z');
    }
    Command::new("kill")
        .args(["-0", &pid.to_string()])
        .status()
        .is_ok_and(|status| status.success())
}
