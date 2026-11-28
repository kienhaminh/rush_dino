//! Jev judges each shell command; the user is asked about one Jev rates risky, or, when Jev cannot answer, one the detector flags.
//!
//! Failure modes this guards:
//! - without the shell sandbox a command that is not plainly read-only runs unasked, is judged by Jev
//!   (which only costs time, since the answer is to ask anyway), or asks with no reason that names the sandbox;
//! - without the shell sandbox a read-only program that reads contents (`cat` of a glob, `head` of a
//!   variable, `find -exec cat`, an interpreter, a recursive `grep`) reads the runtime's secrets unasked;
//! - a plainly read-only command (`ls`, `git status`) waits for Jev and is sent to it, so every look at a file costs two seconds and leaks the command;
//! - a middling score (between the two bars) asks for a command the detector flagged but also for one it did not, or for neither;
//! - a command Jev rates risky runs unasked, or is refused without asking the user (a false alarm is a dead end);
//! - a command Jev rates safe still asks, including one the detector flags (so the user keeps answering false alarms);
//! - the card for a risky command names no reason, or hides the detector's more specific one;
//! - Jev down (HTTP 500) or slower than its budget lets a flagged command run unasked, or asks about an unflagged one;
//! - Jev is not told why the detector flagged a command, or which directory it runs in;
//! - a credential in the command reaches Jev unredacted;
//! - the request is not a Noul question.
//!
//! Writes `danger_jev.json` to `$CARGO_TARGET_TMPDIR`.
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use async_trait::async_trait;
use axum::{extract::State, http::StatusCode, routing::post, Json, Router};
use rushdino_agent::{
    danger::Guard,
    system_broker::{
        InputRequest, InputRequestResult, ShellExecRequest, ShellExecResult, SystemBroker,
    },
    runtime_context::{
        current_tool_execution_context, with_tool_execution_context, ToolExecutionContext,
    },
    Tool,
};
use rushdino_common::{jev::JevClient, Result};
use serde_json::{json, Value};
use tokio::net::TcpListener;

const SECRET: &str = "hunter2-token-value";
const HIDDEN_DELETE: &str =
    "printf 'import shutil\\nshutil.rmtree(\"data\")\\n' > wipe.py && python3 wipe.py";

type Seen = Arc<Mutex<Vec<Value>>>;

async fn jev(State(seen): State<Seen>, Json(request): Json<Value>) -> (StatusCode, Json<Value>) {
    seen.lock().unwrap().push(request.clone());
    let command = request["state"]["command"].as_str().unwrap_or_default();
    let risk = if command.contains("shutil.rmtree") || command.contains("wipe-everything") {
        0.93
    } else if command.contains("gray") {
        0.4
    } else {
        0.02
    };
    if command.contains("broken") {
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({})));
    }
    if command.contains("slow") {
        tokio::time::sleep(Duration::from_secs(4)).await;
    }
    (
        StatusCode::OK,
        Json(json!({
            "model": "jev-latest",
            "answers": {"risky": {"type": "noul", "noul": risk}},
            "usage": {"input_tokens": 10, "output_tokens": 1},
        })),
    )
}

struct Chat {
    asked: Mutex<Vec<InputRequest>>,
    answers: Mutex<Vec<&'static str>>,
}

#[async_trait]
impl SystemBroker for Chat {
    async fn execute_shell(&self, _: ShellExecRequest) -> Result<ShellExecResult> {
        unreachable!()
    }

    async fn request_user_input(&self, request: InputRequest) -> Result<InputRequestResult> {
        self.asked.lock().unwrap().push(request);
        let decision = self.answers.lock().unwrap().remove(0);
        Ok(InputRequestResult::submitted(json!({"decision": decision})))
    }
}

struct Shell {
    ran: Arc<Mutex<Vec<String>>>,
}

#[async_trait]
impl Tool for Shell {
    fn name(&self) -> &str {
        "bash"
    }

    fn description(&self) -> &str {
        "runs a command"
    }

    fn parameters(&self) -> Value {
        json!({"type": "object"})
    }

    async fn execute(&self, args: Value) -> Result<String> {
        self.ran
            .lock()
            .unwrap()
            .push(args["command"].as_str().unwrap().to_owned());
        Ok("ran".to_owned())
    }
}

struct DangerGate {
    shell: Shell,
    guard: Arc<Guard>,
}
impl DangerGate {
    fn wrap(shell: Shell, guard: Arc<Guard>) -> Self {
        Self { shell, guard }
    }
    async fn execute(&self, args: Value) -> Result<String> {
        let context = current_tool_execution_context();
        let chat = context.as_ref().and_then(rushdino_agent::danger::Chat::of);
        let workspace = context
            .as_ref()
            .and_then(|ctx| ctx.workspace_override.as_deref());
        self.guard
            .authorize(
                "scout",
                chat.as_ref(),
                args["command"].as_str().unwrap(),
                workspace,
            )
            .await?;
        self.shell.execute(args).await
    }
}

fn context() -> ToolExecutionContext {
    ToolExecutionContext {
        actor_id: "scout".to_owned(),
        session_id: Some("desktop".to_owned()),
        conversation_id: Some("desktop".to_owned()),
        run_id: Some("run-1".to_owned()),
        delegation_depth: 0,
        turn: rushdino_agent::caller::Turn::Agent,
        permission_policy: rushdino_agent::caller::PermissionPolicy::default(),
        permission_task: None,
        workspace_override: Some("/work/app".into()),
        workspace_fenced: false,
        root_run_id: None,
        root_chat: None,
        parent_context: None,
        ..Default::default()
    }
}

fn questions(chat: &Chat) -> Vec<String> {
    chat.asked
        .lock()
        .unwrap()
        .iter()
        .map(|request| request.payload.spec.description.clone().unwrap_or_default())
        .collect()
}

#[tokio::test]
async fn jev_decides_which_commands_ask_and_the_detector_covers_for_it() {
    let seen = Seen::default();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/jev", listener.local_addr().unwrap());
    let router = Router::new()
        .route("/jev", post(jev))
        .with_state(seen.clone());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });

    let chat = Arc::new(Chat {
        asked: Mutex::default(),
        answers: Mutex::new(vec![
            "deny", "allow", "deny", "deny", "allow", "deny", "deny",
        ]),
    });
    let client = JevClient::with_endpoint("jev-key", endpoint).unwrap();
    let guard = Guard::new(
        chat.clone(),
        Some(Arc::new(client)),
        vec![SECRET.to_owned()],
        "/work/home".into(),
        true,
    );
    let ran = Arc::new(Mutex::new(Vec::<String>::new()));
    let gate = DangerGate::wrap(Shell { ran: ran.clone() }, guard.clone());

    let run = |command: String| {
        let gate = &gate;
        async move {
            with_tool_execution_context(context(), gate.execute(json!({"command": command}))).await
        }
    };
    let jev_calls = || seen.lock().unwrap().len();
    let ran_it = |command: &str| ran.lock().unwrap().iter().any(|c| c == command);
    let mut outcomes = Vec::new();

    // Jev rates it safe: it runs, nobody is asked.
    assert_eq!(run("cargo test".into()).await.unwrap(), "ran");
    assert_eq!(jev_calls(), 1);
    assert!(questions(&chat).is_empty());
    let request = seen.lock().unwrap()[0].clone();
    assert_eq!(request["model"], "jev-latest");
    assert_eq!(request["questions"]["risky"]["type"], "noul");
    assert_eq!(request["state"]["command"], "cargo test");
    assert_eq!(request["state"]["workspace"], "/work/app");
    assert!(request["state"]["flagged"].is_null());
    outcomes.push(json!({"command": "cargo test", "jev": "safe", "ran": true}));

    // A plainly read-only command is not sent to Jev.
    for plain in ["ls -la", "git status", "cat README.md | head -5"] {
        assert_eq!(run(plain.into()).await.unwrap(), "ran");
    }
    assert_eq!(jev_calls(), 1, "a plain command was sent to Jev");
    outcomes
        .push(json!({"command": "ls, git status, cat | head", "jev_asked": false, "ran": true}));

    // An agent with no workspace of its own is judged against the default one.
    let mut bare = context();
    bare.workspace_override = None;
    with_tool_execution_context(bare, gate.execute(json!({"command": "cargo check"})))
        .await
        .unwrap();
    assert_eq!(seen.lock().unwrap()[1]["state"]["workspace"], "/work/home");
    outcomes.push(json!({"command": "cargo check", "workspace": "default"}));

    // The detector flags it, Jev rates it safe: Jev is told why, and it runs without a question.
    assert_eq!(run("rm -rf build".into()).await.unwrap(), "ran");
    assert_eq!(jev_calls(), 3);
    assert_eq!(
        seen.lock().unwrap()[2]["state"]["flagged"],
        "deletes files recursively"
    );
    assert!(questions(&chat).is_empty());
    outcomes.push(json!({"command": "rm -rf build", "flagged": true, "jev": "safe", "ran": true}));

    // The detector passes it, Jev rates it risky: the user is asked, with Jev's reason; Deny stops it.
    let denied = run(HIDDEN_DELETE.into()).await.unwrap_err().to_string();
    assert!(
        denied.contains("The user did not allow this command."),
        "{denied}"
    );
    assert!(!ran_it(HIDDEN_DELETE));
    assert_eq!(questions(&chat).len(), 1);
    assert!(questions(&chat)[0].starts_with(HIDDEN_DELETE));
    assert!(questions(&chat)[0].contains("could do harm that cannot be undone"));
    outcomes.push(json!({"command": HIDDEN_DELETE, "jev": "risky", "user_asked": true, "decision": "deny", "ran": false}));

    // Allow runs it.
    assert_eq!(run(HIDDEN_DELETE.into()).await.unwrap(), "ran");
    assert!(ran_it(HIDDEN_DELETE));
    assert_eq!(questions(&chat).len(), 2);
    outcomes.push(json!({"command": HIDDEN_DELETE, "jev": "risky", "user_asked": true, "decision": "allow", "ran": true}));

    // The detector flags it and Jev rates it risky: the card keeps the detector's more specific reason.
    let wipe = "rm -rf wipe-everything";
    assert!(run(wipe.into()).await.is_err());
    assert!(!ran_it(wipe));
    assert_eq!(questions(&chat).len(), 3);
    assert!(questions(&chat)[2].contains("it deletes files recursively"));
    outcomes.push(json!({"command": wipe, "flagged": true, "jev": "risky", "user_asked": true, "decision": "deny", "ran": false}));

    // A flag lowers the bar: the same middling score asks for a flagged command, not for another.
    assert_eq!(run("cargo gray".into()).await.unwrap(), "ran");
    assert_eq!(questions(&chat).len(), 3);
    assert!(run("rm -rf gray".into()).await.is_err());
    assert_eq!(questions(&chat).len(), 4);
    outcomes.push(json!({"command": "cargo gray", "jev": "0.4", "user_asked": false, "ran": true}));
    outcomes.push(json!({"command": "rm -rf gray", "flagged": true, "jev": "0.4", "user_asked": true, "decision": "deny"}));

    // Jev fails (HTTP 500): an unflagged command runs; a flagged one asks the user.
    assert_eq!(run("cargo broken".into()).await.unwrap(), "ran");
    assert_eq!(questions(&chat).len(), 4);
    assert_eq!(run("rm -rf broken".into()).await.unwrap(), "ran");
    assert_eq!(questions(&chat).len(), 5);
    outcomes.push(json!({"command": "rm -rf broken", "jev": "http 500", "user_asked": true, "decision": "allow"}));

    // Jev is slower than its budget: the detector decides after about the budget.
    let started = Instant::now();
    assert!(run("rm -rf slow".into()).await.is_err());
    let waited = started.elapsed();
    assert!(waited < Duration::from_millis(3200), "waited {waited:?}");
    assert_eq!(questions(&chat).len(), 6);
    assert!(!ran_it("rm -rf slow"));
    outcomes.push(json!({"command": "rm -rf slow", "jev": "slower than budget", "waited_ms": waited.as_millis() as u64, "user_asked": true, "decision": "deny"}));

    // A credential in the command never reaches Jev.
    assert_eq!(run(format!("cargo test {SECRET}")).await.unwrap(), "ran");
    let body = seen.lock().unwrap().last().unwrap().to_string();
    assert!(!body.contains(SECRET), "{body}");
    assert!(body.contains("[REDACTED:credential]"), "{body}");

    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    std::fs::write(
        dir.join("danger_jev.json"),
        serde_json::to_string_pretty(&json!({
            "jev_requests": jev_calls(),
            "questions": questions(&chat),
            "outcomes": outcomes,
        }))
        .unwrap(),
    )
    .unwrap();
}

#[tokio::test]
async fn without_the_shell_sandbox_every_command_that_is_not_read_only_asks() {
    let seen = Seen::default();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/jev", listener.local_addr().unwrap());
    let router = Router::new()
        .route("/jev", post(jev))
        .with_state(seen.clone());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let chat = Arc::new(Chat {
        asked: Mutex::default(),
        answers: Mutex::new(vec!["allow", "deny", "allow"]),
    });
    let client = JevClient::with_endpoint("jev-key", endpoint).unwrap();
    let guard = Guard::new(
        chat.clone(),
        Some(Arc::new(client)),
        vec![SECRET.to_owned()],
        "/work/home".into(),
        false,
    );
    let ran = Arc::new(Mutex::new(Vec::<String>::new()));
    let gate = DangerGate::wrap(Shell { ran: ran.clone() }, guard.clone());
    let run = |command: &str| {
        let gate = &gate;
        let command = command.to_owned();
        async move {
            with_tool_execution_context(context(), gate.execute(json!({"command": command}))).await
        }
    };

    assert_eq!(run("ls -la").await.unwrap(), "ran");
    assert!(questions(&chat).is_empty(), "a read-only command asked");

    assert_eq!(run("cargo test").await.unwrap(), "ran");
    assert_eq!(questions(&chat).len(), 1);
    assert!(
        questions(&chat)[0].contains("runs without the shell sandbox"),
        "{:?}",
        questions(&chat)
    );
    assert!(run("cargo build").await.is_err());
    assert!(!ran.lock().unwrap().iter().any(|c| c == "cargo build"));

    assert_eq!(run("rm -rf build").await.unwrap(), "ran");
    let asked = questions(&chat);
    assert_eq!(asked.len(), 3);
    assert!(
        asked[2].contains("it deletes files recursively"),
        "{asked:?}"
    );

    assert!(
        seen.lock().unwrap().is_empty(),
        "Jev was asked, though the answer is to ask"
    );
}

#[tokio::test]
async fn without_the_shell_sandbox_reading_the_runtime_secrets_asks() {
    let chat = Arc::new(Chat {
        asked: Mutex::default(),
        answers: Mutex::new(vec!["deny"; 8]),
    });
    let guard = Guard::new(chat.clone(), None, Vec::new(), "/work/home".into(), false);
    let ran = Arc::new(Mutex::new(Vec::<String>::new()));
    let gate = DangerGate::wrap(Shell { ran: ran.clone() }, guard);
    let commands = [
        "cat ~/.rushdino/cred*",
        "head $RUSHDINO_HOME/credentials.toml",
        "find ~ -name credentials.toml -exec cat {} +",
        "python -c \"print(open('/work/home/credentials.toml').read())\"",
        "grep -r api_secret",
    ];
    for command in commands {
        let result =
            with_tool_execution_context(context(), gate.execute(json!({ "command": command })))
                .await;
        assert!(result.is_err(), "{command} ran unasked");
    }
    assert_eq!(questions(&chat).len(), commands.len());
    assert!(ran.lock().unwrap().is_empty(), "{:?}", ran.lock().unwrap());

    // Looking at names stays quick.
    let listed =
        with_tool_execution_context(context(), gate.execute(json!({"command": "ls -la ~"}))).await;
    assert_eq!(listed.unwrap(), "ran");
    assert_eq!(questions(&chat).len(), commands.len());
}

#[tokio::test]
async fn jev_receives_the_resolved_working_directory() {
    let seen = Seen::default();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/jev", listener.local_addr().unwrap());
    let router = Router::new()
        .route("/jev", post(jev))
        .with_state(seen.clone());
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let chat = Arc::new(Chat {
        asked: Mutex::default(),
        answers: Mutex::default(),
    });
    let guard = Guard::new(
        chat,
        Some(Arc::new(
            JevClient::with_endpoint("jev-key", endpoint).unwrap(),
        )),
        vec![],
        "/work/home".into(),
        true,
    );
    guard
        .authorize_launch(
            rushdino_agent::danger::GuardPolicy::Standard,
            "scout",
            None,
            "cargo test",
            Some(std::path::Path::new("/work/app")),
            Some(std::path::Path::new("/work/app/subdir")),
            None,
        )
        .await
        .unwrap();
    assert_eq!(
        seen.lock().unwrap()[0]["state"]["workspace"],
        "/work/app/subdir"
    );
    server.abort();
}
