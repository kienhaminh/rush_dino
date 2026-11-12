//! `rushdino projects`, `skills`, `config` and `runs` drive the running server with signed
//! requests. Writes the transcript to `$CARGO_TARGET_TMPDIR/domain_cli.json`.
//!
//! Failure modes this guards:
//! - a command sends unsigned requests, so an HMAC server answers 401;
//! - `--json` prints something other than the server's JSON;
//! - a create, update or delete does not reach the server, or sends keys it ignores;
//! - `skills install` drops instructions piped on stdin;
//! - `config set` patches the wrong key or stores a JSON value as text;
//! - a server error exits zero;
//! - Run admission accepts a noncanonical Project selector instead of refusing it.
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
async fn task_pause_is_rejected_by_cli() {
    let home = tempfile::tempdir().expect("temp home");
    let result = rushdino(home.path(), &["task", "pause", "--id", "task-id"], None).await;
    assert_eq!(result.code, 2, "{}", result.stderr);
    crate::support::assert_error(&result.json(), "unknown_command");
}

#[tokio::test]
async fn domain_commands_drive_projects_skills_config_and_runs() {
    let home = tempfile::tempdir().expect("temp home");
    let home = home.path();
    init::ensure_rushdino_dir_at(home).expect("create home");
    let port = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("free port");
        listener.local_addr().expect("addr").port()
    };
    // Projects need a provider to name their PM; this one is never called.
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

    let folder = home.join("work");
    std::fs::create_dir_all(&folder).expect("project folder");
    let folder = folder.to_str().expect("utf-8 path");
    let created = call!(&[
        "projects",
        "create",
        "--name",
        "Alpha",
        "--description",
        "first",
        "--path",
        folder,
        "--json",
    ])
    .json();
    let id = created["id"].as_str().expect("project id").to_owned();
    assert_eq!(created["name"], "Alpha", "{created}");
    call!(&["projects", "update", &id, "--name", "Beta"]);
    let project = call!(&["projects", "get", &id, "--json"]).json()["project"].clone();
    assert_eq!(project["name"], "Beta", "{project}");
    assert_eq!(project["description"], "first", "{project}");
    let listed = call!(&["projects", "list", "--json"]).json();
    assert!(
        listed["items"]
            .as_array()
            .is_some_and(|items| items.iter().any(|p| p["id"] == id.as_str())),
        "{listed}"
    );
    let human = call!(&["projects", "list"]);
    assert!(human.stdout.contains("Beta"), "{}", human.stdout);
    call!(&["projects", "delete", &id]);
    let gone = rushdino(home, &["projects", "get", &id], None).await;
    assert_ne!(
        gone.code, 0,
        "a deleted project still answers: {}",
        gone.stdout
    );

    // Runs get their own project, which keeps them while they run.
    let runs_id = call!(&["projects", "create", "--name", "Runs", "--path", folder, "--json"])
        .json()["id"]
        .as_str()
        .expect("project id")
        .to_owned();
    let start_args = [
        "run",
        "start",
        "--project-id",
        &runs_id,
        "--message",
        "Check the folder",
    ];
    let admitted = rushdino(home, &start_args, None).await;
    transcript.push(admitted.record(&start_args));
    assert_eq!(admitted.code, 6, "{} {}", admitted.stdout, admitted.stderr);
    let started = admitted.json();
    assert_eq!(started["status"], "accepted", "{started}");
    assert!(started["data"]["run"]["id"].is_string(), "{started}");
    for project in ["Runs", "no-such-project"] {
        let unknown_args = [
            "run",
            "start",
            "--project-id",
            project,
            "--message",
            "Check the folder",
        ];
        let unknown = rushdino(home, &unknown_args, None).await;
        transcript.push(unknown.record(&unknown_args));
        assert_eq!(unknown.code, 4, "{}", unknown.stdout);
        crate::support::assert_error(&unknown.json(), "not_found");
    }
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

    // Tasks, Workflow drafts, Specs and recall reach the same routes the app uses.
    let draft = call!(&[
        "task",
        "create",
        "--project-id",
        &runs_id,
        "--title",
        "Price page",
        "--request",
        "Write the price page",
        "--criterion",
        "The page lists three plans",
    ])
    .json()["data"]
        .clone();
    let task_id = draft["id"].as_str().expect("task id").to_owned();
    assert_eq!(draft["state"], "draft", "{draft}");
    let tasks = call!(&["task", "list", "--project-id", &runs_id]).json()["data"].clone();
    assert!(
        tasks["items"]
            .as_array()
            .is_some_and(|items| items.iter().any(|t| t["id"] == task_id.as_str())),
        "{tasks}"
    );
    let cancelled = call!(&[
        "task",
        "cancel",
        "--id",
        &task_id,
        "--expected-version",
        "0",
    ])
    .json()["data"]
        .clone();
    assert_eq!(cancelled["state"], "cancelled", "{cancelled}");
    let deleted = call!(&[
        "task",
        "delete",
        "--id",
        &task_id,
        "--expected-version",
        "1",
    ])
    .json()["data"]
        .clone();
    assert_eq!(
        deleted,
        json!({"id": task_id, "deleted": true, "version": 2})
    );
    let missing_args = [
        "task",
        "delete",
        "--id",
        &task_id,
        "--expected-version",
        "2",
    ];
    let missing = rushdino(home, &missing_args, None).await;
    transcript.push(missing.record(&missing_args));
    assert_eq!(missing.code, 4, "{}", missing.stdout);
    crate::support::assert_error(&missing.json(), "not_found");

    let process_file = home.join("process.json");
    std::fs::write(
        &process_file,
        json!({"name": "Review", "purpose": "Review a draft", "instructions": "Read and comment.",
               "completionCriteria": ["Every section has a comment"], "enabled": true, "maxNodes": 4,
               "mode": "fixed",
               "graph": {"schemaVersion": 4, "objective": "Review a draft",
                   "criteria": ["Every section has a comment"], "maxConcurrency": 1, "edges": [],
                   "validator": {"source": "return {passed: true, summary: 'ok', criteria: []};",
                                 "criteria": ["Every section has a comment"]},
                   "nodes": [{"id": "comment", "capability": "script",
                       "instructions": "Comment on every section", "dependsOn": [], "inputs": [],
                       "outputs": [], "timeoutSeconds": 60, "maxAttempts": 1,
                       "script": {"source": "return {text: 'commented'};"},
                       "validator": {"source": "return {passed: true, summary: 'ok', criteria: []};",
                                     "criteria": ["Every section has a comment"]},
                       "inputSchema": {"type": "object", "properties": {}, "required": [], "additionalProperties": false},
                       "outputSchema": {"type": "object", "properties": {"text": {"type": "string"}}, "required": ["text"], "additionalProperties": false}}]},
               "validator": {"source": "return {passed: true, summary: 'ok', criteria: []};",
                             "criteria": ["Every section has a comment"]}})
        .to_string(),
    )
    .expect("process file");
    let process_file = process_file.to_str().expect("utf-8 path");
    let process = call!(&["workflow", "create", "--file", process_file, "--json"]).json();
    let process_id = process["id"].as_str().expect("process id").to_owned();
    assert_eq!(process["name"], "Review", "{process}");
    let validator = json!({"source": "return {passed:true, summary:'ok', criteria:input.criteria.map(criterion => ({criterion, passed:true, evidence:[]}))};", "criteria": ["Review complete"]});
    let graph = json!({
        "schemaVersion": 4, "objective": "Review the report", "criteria": ["Review complete"],
        "maxConcurrency": 1, "edges": [], "validator": validator,
        "nodes": [{"id":"review", "capability":"script", "instructions":"Review the report",
            "dependsOn":[], "inputs":[], "outputs":[], "timeoutSeconds":60, "maxAttempts":1,
            "script":{"source":"return {text:'reviewed'};"}, "validator":validator,
            "inputSchema":{"type":"object", "properties":{}, "required":[], "additionalProperties":false},
            "outputSchema":{"type":"object", "properties":{"text":{"type":"string"}}, "required":["text"], "additionalProperties":false}}]
    });
    // A persisted historical run gives the CLI a stable ID to expose in both formats.
    let pool = state.pool();
    let owner: String = sqlx::query_scalar("SELECT operator_id FROM operator WHERE singleton=1")
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    sqlx::query("INSERT INTO works (work_id,owner_id,command_id,request,objective,criteria_json,admission_json,budget_limits_json,deadline_at,state,reason,work_version,event_cursor,revision_id,created_at,updated_at) VALUES ('cli-run',?,'cli-run-command','Review the report','Review the report','[]','{}','{}','2099-01-01T00:00:00Z','completed','completed',1,1,'cli-revision','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')")
        .bind(&owner).execute(pool.as_ref()).await.unwrap();
    let typed_graph = serde_json::from_value(graph.clone()).unwrap();
    let digest = rushdino_common::orchestration::workflow_graph_digest(&typed_graph).unwrap();
    sqlx::query("INSERT INTO workflow_revisions (revision_id,owner_id,work_id,ordinal,graph_json,graph_digest,created_at) VALUES ('cli-revision',?,'cli-run',1,?,?,'2026-01-01T00:00:00Z')")
        .bind(&owner).bind(graph.to_string()).bind(digest).execute(pool.as_ref()).await.unwrap();
    let runs = call!(&["workflow", "run", "list", "--json"]).json();
    assert!(
        runs["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|run| run["workflowId"] == "cli-run"
                && run["objective"] == "Review the report"
                && run["state"] == "completed"),
        "{runs}"
    );
    let runs_text = call!(&["workflow", "run", "list"]);
    assert!(runs_text.stdout.contains("cli-run"), "{}", runs_text.stdout);
    assert!(
        runs_text.stdout.contains("Review the report"),
        "{}",
        runs_text.stdout
    );
    assert!(
        runs_text.stdout.contains("completed"),
        "{}",
        runs_text.stdout
    );

    let scheduled_process_file = home.join("scheduled-process.json");
    std::fs::write(&scheduled_process_file, json!({
        "name":"Scheduled review", "purpose":"Review the report", "instructions":"Review the report",
        "completionCriteria":["Review complete"], "enabled":true, "maxNodes":4,
        "mode":"fixed", "validator":validator, "graph":graph
    }).to_string()).expect("scheduled workflow file");
    let scheduled_process = call!(&[
        "workflow",
        "create",
        "--file",
        scheduled_process_file.to_str().unwrap(),
        "--json"
    ])
    .json();
    let scheduled_process_id = scheduled_process["id"]
        .as_str()
        .expect("scheduled workflow id");
    let path = format!("/api/processes/{scheduled_process_id}/approve");
    let body = serde_json::to_vec(&json!({"expectedVersion":1})).unwrap();
    let now = rushdino_common::time::unix_secs();
    let nonce = "domain-cli-approve-workflow";
    let signature = rushdino_security::auth_hmac::compute_hmac(
        SECRET.as_bytes(),
        &rushdino_security::auth_hmac::canonical_message(now, nonce, "POST", &path, &body),
    );
    let response = reqwest::Client::new()
        .post(format!("{base}{path}"))
        .header(
            reqwest::header::AUTHORIZATION,
            format!("HMAC-SHA256 {now}.{nonce}.{signature}"),
        )
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(body)
        .send()
        .await
        .expect("approve workflow");
    let status = response.status();
    let approved: Value = response.json().await.expect("approval JSON");
    assert!(status.is_success(), "{status}: {approved}");
    assert_eq!(approved["reviewState"], "approved", "{approved}");
    let scheduled = call!(&[
        "cron",
        "create",
        "--schedule",
        "0 10 * * 1",
        "--prompt",
        "Review the report",
        "--workflow",
        scheduled_process_id,
        "--project",
        &runs_id,
        "--title",
        "Weekly review",
        "--criterion",
        "Find errors",
        "--criterion",
        "Summarize changes",
        "--json",
    ])
    .json();
    let scheduled_id = scheduled["id"].as_str().expect("cron id");
    let persisted = call!(&["cron", "get", scheduled_id, "--json"]).json();
    assert_eq!(
        persisted["job"]["schedule"],
        json!({"kind": "cron", "expr": "0 10 * * 1"})
    );
    assert_eq!(
        persisted["job"]["target"],
        json!({
            "kind": "task", "project_id": runs_id, "title": "Weekly review",
            "request": "Review the report", "criteria": ["Find errors", "Summarize changes"],
            "workflow_id": scheduled_process_id,
        })
    );
    for args in [
        vec![
            "cron",
            "create",
            "--schedule",
            "0 10 * * 1",
            "--prompt",
            "Review",
            "--workflow",
            &process_id,
            "--criterion",
            "Done",
        ],
        vec![
            "cron",
            "create",
            "--schedule",
            "0 10 * * 1",
            "--prompt",
            "Review",
            "--workflow",
            &process_id,
            "--project",
            &runs_id,
        ],
    ] {
        let rejected = rushdino(home, &args, None).await;
        transcript.push(rejected.record(&args));
        assert_eq!(rejected.code, 2, "{} {}", rejected.stdout, rejected.stderr);
        assert!(rejected.stderr.contains("required"), "{}", rejected.stderr);
    }
    let mut revised: Value =
        serde_json::from_str(&std::fs::read_to_string(process_file).unwrap()).unwrap();
    revised["name"] = json!("Revised review");
    std::fs::write(process_file, revised.to_string()).expect("revised process file");
    let updated = call!(&[
        "workflow",
        "update",
        &process_id,
        "--file",
        process_file,
        "--json"
    ])
    .json();
    assert_eq!(updated["name"], "Revised review", "{updated}");
    assert_eq!(updated["version"], 2, "{updated}");
    let processes = call!(&["workflow", "list", "--json"]).json();
    assert!(
        processes["items"].as_array().is_some_and(|items| items
            .iter()
            .any(|p| p["id"] == process_id.as_str()
                && p["name"] == "Revised review"
                && p["version"] == 2)),
        "{processes}"
    );

    let detail = call!(&["workflow", "get", &process_id, "--json"]).json();
    assert_eq!(detail["id"], process_id, "{detail}");
    assert_eq!(detail["name"], "Revised review", "{detail}");
    assert_eq!(detail["version"], 2, "{detail}");

    for removed in ["reusable", "catalog"] {
        let args = ["workflow", removed, "--json"];
        let rejected = rushdino(home, &args, None).await;
        transcript.push(rejected.record(&args));
        assert_eq!(rejected.code, 2, "{} {}", rejected.stdout, rejected.stderr);
        assert!(
            rejected.stderr.contains("unrecognized subcommand"),
            "{}",
            rejected.stderr
        );
    }

    let specs = call!(&["project", "spec", "list", "--project", &runs_id, "--json"]).json();
    assert!(specs["items"].is_array(), "{specs}");
    let spec_file = home.join("login.md");
    std::fs::write(
        &spec_file,
        "# Login\n\n## Goal\nOperators sign in.\n\n## Scope\nPassword login.\n\n\
         ## Acceptance criteria\n- AC-1: sessions expire after 30 minutes.\n",
    )
    .expect("spec file");
    let spec_file = spec_file.to_str().expect("utf-8 path");
    let drafted = call!(&[
        "project",
        "spec",
        "draft",
        "--project",
        &runs_id,
        "login",
        "--title",
        "Login",
        "--file",
        spec_file,
        "--json"
    ])
    .json();
    assert_eq!(drafted["revision"]["state"], "draft", "{drafted}");
    let submitted = call!(&[
        "project",
        "spec",
        "submit",
        "--project",
        &runs_id,
        "login",
        "--json"
    ])
    .json();
    assert_eq!(submitted["revision"]["state"], "submitted", "{submitted}");

    std::fs::write(
        home.join("MEMORY.md"),
        "# Preferences\nThe user drinks oolong tea.\n",
    )
    .expect("memory file");
    let recalled = call!(&["memory", "search", "oolong", "--json"]);
    assert!(recalled.stdout.contains("oolong"), "{}", recalled.stdout);
    let history = call!(&["session", "search", "price", "--json"]).json();
    assert!(history.is_object() || history.is_array(), "{history}");
    let library = call!(&[
        "knowledge",
        "search",
        "price",
        "--project",
        &runs_id,
        "--json"
    ]);
    assert!(!library.stdout.trim().is_empty());
    // From a teammate's shell, `agent message` sends as that teammate (ADR 0045).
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
    // The tokens the server issues an agent's `bash` command (ADR 0061).
    let issue = |caller: rushdino_agent::caller::Caller| {
        state
            .runtime
            .caller_tokens()
            .issue(caller, std::time::Duration::from_secs(600))
    };
    let probe = |project: Option<&str>, depth: u8| rushdino_agent::caller::Caller {
        actor: "probe".to_owned(),
        conversation: Some("desktop".to_owned()),
        project: project.map(str::to_owned),
        depth,
        ..Default::default()
    };
    let probe_token = issue(probe(None, 0));
    let caller = probe_token.secret().to_owned();
    let message = ["agent", "message", "probe", "--message", "Rows are clean."].map(str::to_owned);
    let home_path = home.to_path_buf();
    let sent =
        tokio::task::spawn_blocking(move || run_as(&home_path, &message, None, Some(&caller)))
            .await
            .expect("run rushdino");
    assert_eq!(sent.code, 0, "{}", sent.stderr);
    assert!(sent.stdout.contains("to probe"), "{}", sent.stdout);
    let pool = rushdino_common::db::init_pool(&home.join("data.db"))
        .await
        .expect("open pool");
    let (from, queue): (String, String) =
        sqlx::query_as("SELECT from_agent, queue_key FROM agent_messages WHERE to_agent = 'probe'")
            .fetch_one(&pool)
            .await
            .expect("sent message");
    assert_eq!((from.as_str(), queue.as_str()), ("probe", "probe@desktop"));
    pool.close().await;
    let deleted = call!(&["agent", "delete", "probe", "--json"]).json();
    assert_eq!(deleted["deleted"], true, "{deleted}");
    let agents = call!(&["agent", "list", "--json"]).json();
    assert!(
        !agents["items"]
            .as_array()
            .is_some_and(|items| items.iter().any(|agent| agent["id"] == "probe")),
        "{agents}"
    );
    // An agent's CLI call is narrowed to its Project, and a delegated one controls no Tasks
    // (ADR 0053): the routes and the catalog apply the same rules for every caller.
    let as_agent = |token: &rushdino_agent::caller_tokens::CallerToken, args: &[&str]| {
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        let home = home.to_path_buf();
        let token = token.secret().to_owned();
        tokio::task::spawn_blocking(move || run_as(&home, &args, None, Some(&token)))
    };
    let elsewhere_token = issue(probe(Some("elsewhere"), 0));
    let elsewhere = &elsewhere_token;
    let listed = as_agent(elsewhere, &["task", "list", "--project-id", &runs_id])
        .await
        .expect("run rushdino");
    assert_ne!(listed.code, 0, "{}", listed.stdout);
    let own = as_agent(elsewhere, &["task", "list"])
        .await
        .expect("run rushdino");
    assert_eq!(own.code, 0, "{}", own.stderr);
    assert_eq!(own.json()["data"]["items"], json!([]), "{}", own.stdout);
    let foreign = as_agent(
        elsewhere,
        &["project", "get", "--project-id", &runs_id, "--json"],
    )
    .await
    .expect("run rushdino");
    assert!(
        foreign.stdout.contains("project_mismatch") || foreign.stdout.contains("another Project"),
        "{} {}",
        foreign.stdout,
        foreign.stderr
    );
    let delegated_token = issue(probe(None, 1));
    let delegated = &delegated_token;
    let refused = as_agent(
        delegated,
        &[
            "task",
            "create",
            "--project-id",
            &runs_id,
            "--title",
            "Nope",
            "--request",
            "Nope",
            "--criterion",
            "Never",
        ],
    )
    .await
    .expect("run rushdino");
    assert_eq!(refused.code, 2, "{}", refused.stdout);
    crate::support::assert_error(&refused.json(), "unknown_command");
    // `project` is shared: catalog actions answer with an envelope, the rest are domain commands.
    let renamed = call!(&["project", "update", &runs_id, "--name", "Runs2", "--json"]).json();
    assert!(renamed.is_object(), "{renamed}");
    let listed = call!(&["project", "list", "--json"]).json();
    assert_eq!(listed["status"], "succeeded", "{listed}");

    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("domain_cli.json");
    std::fs::write(&path, serde_json::to_string_pretty(&transcript).unwrap())
        .expect("write artifact");
}
