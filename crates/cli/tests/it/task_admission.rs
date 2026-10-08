//! H05: scoped task admission and request identity recovery (A01, A06, A15,
//! A27, A28). Production `build_app_with_state`, real migrations and
//! listeners, the real `rushdino` binary, HMAC and task credentials, a
//! recorded LLM at the HTTP seam and a TCP proxy that loses replies.
//! Evidence goes to `$CARGO_TARGET_TMPDIR/task_admission/`.
//!
//! Failure modes this guards:
//! - a lost admission reply plus a retry or receipt lookup creates a second
//!   run or task, or the CLI retries under a new request ID;
//! - the request ID is not journaled (with its payload digest) before the
//!   first network send, is not printed to stderr, or the journal holds a
//!   credential;
//! - a journaled ID is resent with a changed payload, or the server accepts a
//!   changed command, version or payload under a used ID;
//! - concurrent duplicates create two runs, tasks, receipts or invocations;
//! - admission starts a second chat loop, or the broker creates a task for a
//!   run that already has one;
//! - grants, roles, owners, run or project attribution are taken from request
//!   or model fields;
//! - a task is admitted into a conversation bound to another project or none;
//! - a task credential reaches initial admission or any legacy route, works
//!   for another task, survives rotation or a restart, is renewed without
//!   the signed operator, or falls back to the operator secret when it
//!   fails (with HMAC on or off); the CLI reads a task credential from its
//!   environment;
//! - concurrent invocations exceed the task's admission limit, or the limit,
//!   deadline or consumption reset on restart or re-activation;
//! - a pinned Epoch/catalog outranks deadline expiry or run abort;
//! - task spend is not attributed to its project, is charged twice, escapes
//!   the project cap, or a project-cap overrun still admits a task;
//! - credentials appear in evidence.
use crate::support;

use std::{
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use axum::{extract::State, routing::post, Json, Router};
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};
use support::{
    assert_error, cli, cli_env, free_port, head_commit, serve, start_server, write_home, Evidence,
    Http, PROVIDER_KEY, TASK_HEADER,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::Notify,
};

const SECRET: &str = "task-admission-operator-secret-71ae";
const PRICED_MODEL: &str = "gpt-6-astra";
const VOLATILE: [&str; 3] = ["requestId", "invocationId", "trace"];

#[derive(Clone, Default)]
struct Llm {
    requests: Arc<Mutex<Vec<Value>>>,
    hold: Arc<Notify>,
}

fn objective_of(content: &str) -> &str {
    content
        .lines()
        .find_map(|line| line.strip_prefix("Objective: "))
        .unwrap_or(content)
}

/// The objective is a JSON list of `command` tool calls made in order;
/// `HOLD` waits for the test; anything else answers in plain text.
async fn recorded_llm(State(llm): State<Llm>, Json(body): Json<Value>) -> String {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    llm.requests.lock().unwrap().push(body);
    let user = messages
        .iter()
        .rposition(|m| m["role"] == "user")
        .unwrap_or(0);
    let objective = objective_of(messages[user]["content"].as_str().unwrap_or_default()).to_owned();
    if objective == "HOLD" {
        llm.hold.notified().await;
    }
    let done = messages[user..]
        .iter()
        .filter(|m| m["role"] == "tool")
        .count();
    let calls: Vec<Value> = serde_json::from_str(&objective).unwrap_or_default();
    let usage = json!({"prompt_tokens": 40, "completion_tokens": 2, "total_tokens": 42});
    let chunk = match calls.get(done) {
        Some(call) => json!({"choices": [{"index": 0, "delta": {"tool_calls": [{
            "index": 0,
            "id": format!("call_{}", messages.len()),
            "type": "function",
            "function": {"name": "command", "arguments": call.to_string()},
        }]}, "finish_reason": "tool_calls"}], "usage": usage}),
        None => {
            json!({"choices": [{"index": 0, "delta": {"content": "done"}, "finish_reason": "stop"}], "usage": usage})
        }
    };
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

/// Forwards each request to the server, then closes the client connection
/// as soon as the reply starts: the effect happens, the reply is lost.
async fn lossy_proxy(target: u16) -> (u16, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("proxy");
    let port = listener.local_addr().unwrap().port();
    let lost = Arc::new(AtomicUsize::new(0));
    let counter = lost.clone();
    tokio::spawn(async move {
        loop {
            let Ok((client, _)) = listener.accept().await else {
                return;
            };
            let server = TcpStream::connect(("127.0.0.1", target))
                .await
                .expect("reach server");
            let (mut client_read, client_write) = client.into_split();
            let (mut server_read, mut server_write) = server.into_split();
            tokio::spawn(async move {
                let _ = tokio::io::copy(&mut client_read, &mut server_write).await;
            });
            let counter = counter.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 1024];
                if matches!(server_read.read(&mut buf).await, Ok(n) if n > 0) {
                    counter.fetch_add(1, Ordering::SeqCst);
                }
                let mut client_write = client_write;
                let _ = client_write.shutdown().await;
            });
        }
    });
    (port, lost)
}

fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("rdtask_") {
        out.push_str(&rest[..at]);
        out.push_str("rdtask_<redacted>");
        rest = rest[at + 7..]
            .trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    }
    out.push_str(rest);
    out
}

fn stable(envelope: &Value) -> Value {
    support::stable(envelope, &VOLATILE)
}

fn token(envelope: &Value) -> String {
    envelope["data"]["credential"]["token"]
        .as_str()
        .unwrap_or_else(|| panic!("credential in {envelope}"))
        .to_owned()
}

fn admission(request_id: &str, arguments: Value) -> Value {
    json!({
        "protocolVersion": 1,
        "commandId": "exec.task",
        "contractVersion": 1,
        "requestId": request_id,
        "arguments": arguments,
    })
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

async fn count(db: &SqlitePool, sql: &str, bind: &str) -> i64 {
    let binds = sql.matches('?').count();
    let mut query = sqlx::query_scalar(sql);
    for _ in 0..binds {
        query = query.bind(bind);
    }
    query
        .fetch_one(db)
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"))
}

async fn db_counts(db: &SqlitePool, phase: &str) -> Value {
    let mut counts = json!({"phase": phase});
    for (key, table) in [
        ("runs", "runtime_runs"),
        ("tasks", "command_tasks"),
        ("admissions", "command_task_admissions"),
        ("invocations", "command_invocations"),
        ("ledgerRows", "spend_ledger"),
    ] {
        counts[key] =
            json!(count(db, &format!("SELECT COUNT(*) FROM {table} WHERE ? = ?"), "").await);
    }
    counts
}

async fn wait_run(http: &Http, run_id: &str) -> Value {
    let (status, run) = http
        .get(&format!(
            "/api/runs/{run_id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert_eq!(status, 200, "{run}");
    run
}

/// Tool results of the run whose objective is `objective`, in call order.
fn tool_results(llm: &Llm, objective: &str) -> Vec<Value> {
    let requests = llm.requests.lock().unwrap();
    let last = requests
        .iter()
        .filter(|body| {
            body["messages"].as_array().is_some_and(|all| {
                all.iter().any(|m| {
                    m["role"] == "user"
                        && m["content"]
                            .as_str()
                            .is_some_and(|c| objective_of(c) == objective)
                })
            })
        })
        .max_by_key(|body| body["messages"].as_array().map_or(0, Vec::len))
        .unwrap_or_else(|| panic!("no llm request for {objective}"));
    last["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| serde_json::from_str(m["content"].as_str().unwrap()).expect("tool envelope"))
        .collect()
}

fn journal(dir: &Path) -> Vec<Value> {
    let Ok(entries) = std::fs::read_dir(dir.join("command-journal")) else {
        return Vec::new();
    };
    let mut items: Vec<Value> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .map(|e| serde_json::from_slice(&std::fs::read(e.path()).unwrap()).expect("journal json"))
        .collect();
    items.sort_by_key(|v| v["createdAt"].as_str().unwrap_or_default().to_owned());
    items
}

async fn create_project(http: &Http, name: &str) -> String {
    let (status, project) = http.post("/api/projects", &json!({"name": name})).await;
    assert!(status == 200 || status == 201, "{project}");
    project["id"].as_str().expect("project id").to_owned()
}

async fn historical_project_conversation(db: &SqlitePool, project: &str) -> String {
    let id = uuid::Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO conversations (id, title, kind, owner_id, source, project_id, created_at, updated_at) \
         VALUES (?, 'historical Project transcript', 'user', 'local', 'desktop', ?, \
         strftime('%Y-%m-%dT%H:%M:%fZ', 'now'), strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
    )
    .bind(&id)
    .bind(project)
    .execute(db)
    .await
    .expect("persist historical Project transcript");
    id
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tasks_are_admitted_once_and_recovered_across_lost_replies() {
    let mut ev = Evidence::default();
    let llm = Llm::default();
    let llm_base = serve(
        Router::new()
            .route("/v1/chat/completions", post(recorded_llm))
            .with_state(llm.clone()),
    )
    .await;

    let home_dir = tempfile::tempdir().expect("home");
    let home = home_dir.path();
    let port = free_port();
    let mut config = write_home(home, port, true, SECRET, Some(&llm_base));
    config.profiles[0].default_model = PRICED_MODEL.to_owned();
    config
        .save_to_path(&home.join("config.toml"))
        .expect("save config");
    let server = start_server(home, config).await;
    let http = Http::new(port, Some(SECRET));
    let db = SqlitePool::connect(&format!("sqlite://{}", home.join("data.db").display()))
        .await
        .expect("observe db");

    let p1 = create_project(&http, "alpha").await;
    let p2 = create_project(&http, "beta").await;
    let c1 = "desktop".to_owned();
    let c2 = c1.clone();
    let historical = historical_project_conversation(&db, &p2).await;
    let (_, unbound) = http
        .post(
            "/api/conversations",
            &json!({"source": "mobile", "title": "unbound"}),
        )
        .await;
    let unbound = unbound["id"].as_str().unwrap().to_owned();
    let runs_for_project = |project: String| {
        let db = db.clone();
        async move {
            count(
                &db,
                "SELECT COUNT(*) FROM runtime_run_projects WHERE project_id = ?",
                &project,
            )
            .await
        }
    };

    let mut phases = vec![db_counts(&db, "start").await];
    // A15/A28: nothing reachable; the ID is journaled before any send.
    let dead_dir = tempfile::tempdir().expect("dead home");
    write_home(dead_dir.path(), free_port(), true, SECRET, None);
    let args = [
        "exec",
        "task",
        "--project-id",
        &p1,
        "--conversation-id",
        &c1,
        "--objective",
        "idle",
        "--mode",
        "reasoning",
    ];
    let dead = cli(dead_dir.path(), &args).await;
    ev.cli("A15.unreachable", &args, &dead);
    assert_eq!(dead.code, 7, "{}", dead.stdout);
    let dead_env = dead.envelope();
    assert_eq!(dead_env["status"], "unknown", "{dead_env}");
    let dead_id = dead_env["requestId"].as_str().unwrap().to_owned();
    assert!(dead.stderr.contains(&dead_id), "{}", dead.stderr);
    let dead_journal = journal(dead_dir.path());
    assert_eq!(dead_journal.len(), 1, "{dead_journal:?}");
    assert_eq!(dead_journal[0]["requestId"], dead_id);
    assert_eq!(dead_journal[0]["commandId"], "exec.task");
    assert_eq!(dead_journal[0]["contractVersion"], 1);
    assert!(dead_journal[0]["payloadDigest"].as_str().unwrap().len() == 64);
    assert_eq!(runs_for_project(p1.clone()).await, 0);

    // A28: admission through a proxy that loses the reply.
    let (proxy_port, lost) = lossy_proxy(port).await;
    let client_dir = tempfile::tempdir().expect("client home");
    let client = client_dir.path();
    write_home(client, proxy_port, true, SECRET, None);
    let calls = json!([
        {"commandId": "catalog.list", "contractVersion": 1, "arguments": {"scope": "exec"}},
        {"commandId": "exec.task", "contractVersion": 1, "arguments": {"mode": "reasoning"}},
        {"commandId": "exec.task", "contractVersion": 1, "arguments": {"mode": "reasoning", "projectId": p2}},
        {"commandId": "exec.task", "contractVersion": 1, "arguments": {"mode": "reasoning", "limits": {"maxAdmissions": 64}}},
        {"commandId": "catalog.list", "contractVersion": 1, "taskId": "task-of-someone-else"},
        {"commandId": "exec.task", "contractVersion": 1, "arguments": {"mode": "auto"}},
    ])
    .to_string();
    let args = [
        "exec",
        "task",
        "--project-id",
        &p1,
        "--conversation-id",
        &c1,
        "--objective",
        &calls,
        "--mode",
        "reasoning",
    ];
    let lost_reply = cli(client, &args).await;
    ev.cli("A28.lost-reply", &args, &lost_reply);
    assert_eq!(
        lost_reply.code, 7,
        "{}\n{}",
        lost_reply.stdout, lost_reply.stderr
    );
    assert_eq!(lost.load(Ordering::SeqCst), 1, "the server answered");
    let lost_env = lost_reply.envelope();
    assert_eq!(lost_env["status"], "unknown");
    let x = lost_env["requestId"].as_str().unwrap().to_owned();
    let announced = lost_reply.stderr.find(&x).expect("request id on stderr");
    assert!(
        announced < lost_reply.stderr.find("transport_unavailable").unwrap(),
        "announced before the failure: {}",
        lost_reply.stderr
    );
    let client_journal = journal(client);
    assert_eq!(client_journal.len(), 1);
    assert_eq!(client_journal[0]["requestId"], x);
    assert_eq!(
        runs_for_project(p1.clone()).await,
        1,
        "the lost admission ran once"
    );
    phases.push(db_counts(&db, "after-lost-reply").await);
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM command_task_admissions WHERE request_id = ?",
            &x
        )
        .await,
        1
    );

    // Network is back: a changed payload under the journaled ID never leaves.
    write_home(client, port, true, SECRET, None);
    let changed = [
        "exec",
        "task",
        "--project-id",
        &p1,
        "--conversation-id",
        &c1,
        "--objective",
        "other",
        "--mode",
        "reasoning",
        "--request-id",
        &x,
    ];
    let conflict = cli(client, &changed).await;
    ev.cli("A06.local-conflict", &changed, &conflict);
    assert_eq!(conflict.code, 4, "{}", conflict.stdout);
    assert_error(&conflict.envelope(), "request_conflict");
    assert_eq!(journal(client), client_journal, "journal unchanged");

    // Same ID and payload recovers the single admission.
    let retry_args: Vec<&str> = args.iter().copied().chain(["--request-id", &x]).collect();
    let retry = cli(client, &retry_args).await;
    ev.cli("A28.retry", &retry_args, &retry);
    assert_eq!(retry.code, 6, "accepted is pending work: {}", retry.stderr);
    let retried = retry.envelope();
    assert_eq!(retried["status"], "accepted");
    assert_eq!(retried["replayed"], true);
    assert_eq!(retried["requestId"], x);
    assert_eq!(
        retried["data"]["payloadDigest"],
        client_journal[0]["payloadDigest"]
    );
    let t1 = retried["data"]["taskId"].as_str().unwrap().to_owned();
    let run1 = retried["data"]["runId"].as_str().unwrap().to_owned();
    assert_eq!(retried["data"]["projectId"], p1);
    assert_eq!(retried["data"]["conversationId"], c1);
    assert_eq!(retried["data"]["mode"], "reasoning");
    assert_eq!(retried["data"]["credential"]["version"], 2);
    let retry_token = token(&retried);
    assert_eq!(runs_for_project(p1.clone()).await, 1);
    assert_eq!(journal(client).len(), 1);
    phases.push(db_counts(&db, "after-same-id-retry").await);

    // Receipt lookup: same binding, rotated credential.
    let (status, receipt) = http.get(&format!("/api/commands/v1/receipts/{x}")).await;
    ev.record(
        "A28.receipt",
        "http",
        json!({"status": status, "body": redact(&receipt.to_string())}),
    );
    assert_eq!(status, 202, "{receipt}");
    assert_eq!(receipt["replayed"], true);
    assert_eq!(receipt["data"]["taskId"], t1);
    assert_eq!(receipt["data"]["runId"], run1);
    assert_eq!(receipt["data"]["credential"]["version"], 3);
    let t1_token = token(&receipt);
    let (status, stale) = Http::task(port, &retry_token)
        .invoke("catalog.list", 1, json!({}))
        .await;
    assert_eq!(status, 401, "rotated credential is dead: {stale}");
    assert_error(&stale, "unauthenticated");
    let (status, missing) = http.get("/api/commands/v1/receipts/never-sent").await;
    assert_eq!(status, 404, "{missing}");
    assert_error(&missing, "receipt_not_found");

    // The run bound by admission is the broker's task; no second loop.
    let finished = wait_run(&http, &run1).await;
    ev.record("A28.run", "http", finished.clone());
    assert_eq!(finished["state"], "completed", "{finished}");
    let results = tool_results(&llm, &calls);
    ev.record("A28.broker", "tool", json!(results));
    assert_eq!(results.len(), 6, "{results:?}");
    let tool_list = &results[0];
    assert_eq!(tool_list["status"], "succeeded", "{tool_list}");
    assert_eq!(tool_list["trace"]["taskId"], t1);
    assert_eq!(results[1]["status"], "succeeded", "{}", results[1]);
    assert_eq!(results[1]["data"]["taskId"], t1);
    assert_eq!(results[1]["data"]["runId"], run1);
    assert!(
        results[1]["data"].get("credential").is_none(),
        "{}",
        results[1]
    );
    assert_error(&results[2], "invalid_arguments");
    assert_error(&results[3], "task_active");
    assert_error(&results[4], "invalid_arguments");
    assert_error(&results[5], "command_unavailable");
    assert_eq!(
        runs_for_project(p1.clone()).await,
        1,
        "no duplicate task run"
    );
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM command_tasks WHERE run_id = ?",
            &run1
        )
        .await,
        1
    );

    // A01: one command, three adapters, one task. The task credential is an
    // HTTP header only; a task-mode CLI exists only inside a domain.
    let t1_http = Http::task(port, &t1_token);
    let (status, task_list) = t1_http
        .post(
            "/api/commands/v1/invoke",
            &envelope(
                "catalog.list",
                &uuid::Uuid::new_v4().to_string(),
                json!({"scope": "exec"}),
            ),
        )
        .await;
    ev.record(
        "A01.task-http",
        "http",
        json!({"status": status, "body": task_list}),
    );
    assert_eq!(status, 200, "{task_list}");
    assert_eq!(task_list["trace"]["taskId"], t1);
    assert_eq!(task_list["trace"]["principal"], "task");
    let args = ["catalog", "list", "--scope", "exec", "--task-id", &t1];
    let joined = cli(home, &args).await;
    ev.cli("A01.operator-join", &args, &joined);
    assert_eq!(joined.code, 0, "{}", joined.stderr);
    let joined = joined.envelope();
    assert_eq!(joined["trace"]["taskId"], t1);
    assert_eq!(joined["trace"]["principal"], "operator");
    assert_eq!(stable(&task_list), stable(&joined));
    assert_eq!(stable(&task_list), stable(tool_list));
    let args = ["catalog", "list", "--scope", "exec"];
    let env_token = cli_env(home, &[("RUSHDINO_TASK_TOKEN", t1_token.as_str())], &args).await;
    ev.cli("A28.env-token-ignored", &args, &env_token);
    assert_eq!(env_token.code, 0, "{}", env_token.stderr);
    assert_ne!(
        env_token.envelope()["trace"]["principal"],
        "task",
        "the CLI reads no task credential from its environment"
    );
    let mut rejoin_request = envelope(
        "exec.task",
        &uuid::Uuid::new_v4().to_string(),
        json!({"mode": "reasoning"}),
    );
    rejoin_request["taskId"] = json!(t1);
    let (status, rejoin) = t1_http
        .post("/api/commands/v1/invoke", &rejoin_request)
        .await;
    ev.record(
        "A28.task-join",
        "http",
        json!({"status": status, "body": rejoin}),
    );
    assert_eq!(status, 200, "{rejoin}");
    assert_eq!(rejoin["data"]["taskId"], t1);
    assert_eq!(rejoin["data"]["runId"], run1);
    assert_eq!(rejoin["data"]["limits"], receipt["data"]["limits"]);
    assert_eq!(runs_for_project(p1.clone()).await, 1);

    // Task credentials never reach admission, legacy routes or other tasks,
    // and a failing credential never falls back to the operator secret.
    let (status, escalate) = t1_http
        .post(
            "/api/commands/v1/tasks",
            &admission(
                &uuid::Uuid::new_v4().to_string(),
                json!({"projectId": p1, "conversationId": c1, "objective": "idle", "mode": "reasoning"}),
            ),
        )
        .await;
    ev.record(
        "A28.task-admits",
        "http",
        json!({"status": status, "body": escalate}),
    );
    assert_eq!(status, 403, "{escalate}");
    assert_error(&escalate, "capability_denied");
    let (status, bogus) = Http::task(port, "rdtask_bogus")
        .invoke("system.health", 1, json!({}))
        .await;
    ev.record(
        "A28.no-fallback",
        "http",
        json!({"status": status, "body": bogus}),
    );
    assert_eq!(status, 401, "{bogus}");
    assert_error(&bogus, "unauthenticated");
    for (method, path) in [
        ("GET", "/api/config"),
        ("GET", "/api/projects"),
        ("POST", "/api/runs"),
        ("GET", "/api/system/kill-switch"),
    ] {
        let body = (method == "POST").then(|| br#"{"message":"x"}"#.to_vec());
        let (status, body) = t1_http.send(method, path, body).await;
        ev.record(
            "A28.legacy",
            "http",
            json!({"path": path, "status": status, "body": body}),
        );
        assert_eq!(status, 403, "{path}: {body}");
    }
    let mut both = reqwest::Client::new()
        .get(format!("http://127.0.0.1:{port}/api/commands/v1/catalog"))
        .header(TASK_HEADER, &t1_token);
    both = both.header("authorization", "HMAC-SHA256 0.0.0");
    assert_eq!(both.send().await.unwrap().status().as_u16(), 401);

    // A06: concurrent duplicate admission, then a changed payload.
    let y = uuid::Uuid::new_v4().to_string();
    let quiet =
        json!({"projectId": p1, "conversationId": c1, "objective": "idle", "mode": "reasoning"});
    let replies = futures::future::join_all((0..8).map(|_| {
        let http = Http::new(port, Some(SECRET));
        let body = admission(&y, quiet.clone());
        async move { http.post("/api/commands/v1/tasks", &body).await }
    }))
    .await;
    let fresh = replies
        .iter()
        .filter(|(_, b)| b["replayed"] == false)
        .count();
    ev.record("A06.admission", "http", json!(replies.iter().map(|(s, b)| json!({"status": s, "taskId": b["data"]["taskId"], "replayed": b["replayed"]})).collect::<Vec<_>>()));
    assert_eq!(fresh, 1, "{replies:?}");
    let t_dup = replies[0].1["data"]["taskId"].clone();
    for (status, body) in &replies {
        assert_eq!(*status, 202, "{body}");
        assert_eq!(body["data"]["taskId"], t_dup);
        assert_eq!(body["data"]["runId"], replies[0].1["data"]["runId"]);
    }
    assert_eq!(runs_for_project(p1.clone()).await, 2);
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM command_task_admissions WHERE request_id = ?",
            &y
        )
        .await,
        1
    );
    let mut changed = quiet.clone();
    changed["objective"] = json!("something else");
    let (status, conflict) = http
        .post("/api/commands/v1/tasks", &admission(&y, changed))
        .await;
    ev.record(
        "A06.admission-conflict",
        "http",
        json!({"status": status, "body": conflict}),
    );
    assert_eq!(status, 409, "{conflict}");
    assert_error(&conflict, "request_conflict");

    // Grants, roles and attribution never come from request fields.
    for extra in ["runId", "grant", "role", "ownerId"] {
        let mut arguments = quiet.clone();
        arguments[extra] = json!("forged");
        let (status, rejected) = http
            .post(
                "/api/commands/v1/tasks",
                &admission(&uuid::Uuid::new_v4().to_string(), arguments),
            )
            .await;
        assert_eq!(status, 400, "{extra}: {rejected}");
        assert_error(&rejected, "invalid_arguments");
    }
    let mut forged = admission(&uuid::Uuid::new_v4().to_string(), quiet.clone());
    forged["principal"] = json!("operator");
    let (status, rejected) = http.post("/api/commands/v1/tasks", &forged).await;
    assert_eq!(status, 400, "{rejected}");
    assert_eq!(
        runs_for_project(p1.clone()).await,
        2,
        "rejections admit nothing"
    );

    // A27: every Project-bound transcript is read-only; only Main can admit.
    let before_rejections = runs_for_project(p1.clone()).await;
    for (project, conversation, code) in [
        (p2.as_str(), historical.as_str(), "project_mismatch"),
        (p1.as_str(), historical.as_str(), "project_mismatch"),
        (p1.as_str(), unbound.as_str(), "project_mismatch"),
        (p1.as_str(), "no-such-conversation", "task_not_found"),
        ("no-such-project", "desktop", "project_mismatch"),
    ] {
        let (status, rejected) = http
            .post(
                "/api/commands/v1/tasks",
                &admission(
                    &uuid::Uuid::new_v4().to_string(),
                    json!({"projectId": project, "conversationId": conversation, "objective": "idle", "mode": "reasoning"}),
                ),
            )
            .await;
        ev.record(
            "A27.binding",
            "http",
            json!({"status": status, "body": rejected}),
        );
        assert_error(&rejected, code);
        assert!(status == 403 || status == 404, "{rejected}");
    }
    assert_eq!(runs_for_project(p1.clone()).await, before_rejections);

    // A06: concurrent duplicate invocation within a task, then conflicts.
    let z = uuid::Uuid::new_v4().to_string();
    let replies = futures::future::join_all((0..8).map(|_| {
        let http = Http::task(port, &t1_token);
        let body = envelope("catalog.list", &z, json!({}));
        async move { http.post("/api/commands/v1/invoke", &body).await }
    }))
    .await;
    assert_eq!(
        replies
            .iter()
            .filter(|(_, b)| b["replayed"] == false)
            .count(),
        1,
        "{replies:?}"
    );
    let invocation = replies[0].1["invocationId"].clone();
    assert!(
        replies
            .iter()
            .all(|(s, b)| *s == 200 && b["invocationId"] == invocation),
        "{replies:?}"
    );
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM command_invocations WHERE request_id = ?",
            &z
        )
        .await,
        1
    );
    for (command, version) in [("system.health", 1), ("catalog.list", 2)] {
        let mut body = envelope(command, &z, json!({}));
        body["contractVersion"] = json!(version);
        let (status, rejected) = t1_http.post("/api/commands/v1/invoke", &body).await;
        ev.record(
            "A06.invoke-conflict",
            "http",
            json!({"status": status, "body": rejected}),
        );
        assert_eq!(status, 409, "{rejected}");
        assert_error(&rejected, "request_conflict");
    }
    let (status, changed) = t1_http
        .post(
            "/api/commands/v1/invoke",
            &envelope("catalog.list", &z, json!({"scope": "exec"})),
        )
        .await;
    assert_eq!(status, 409, "{changed}");
    let (status, own) = t1_http.get(&format!("/api/commands/v1/receipts/{z}")).await;
    assert_eq!(status, 200, "{own}");
    assert_eq!(own["invocationId"], invocation);
    assert_eq!(own["replayed"], true);
    let (status, via_operator) = http
        .get(&format!("/api/commands/v1/receipts/{z}?taskId={t1}"))
        .await;
    assert_eq!(status, 200, "{via_operator}");
    assert_eq!(via_operator["invocationId"], invocation);
    let (status, not_own) = http.get(&format!("/api/commands/v1/receipts/{z}")).await;
    assert_eq!(
        status, 404,
        "operator without taskId sees only its admissions: {not_own}"
    );

    // Epoch pin (#83): the task keeps its Epoch while the prompt changes under it.
    let pinned = receipt["data"]["pinned"].clone();
    assert!(pinned["epochId"].is_string(), "{pinned}");
    assert!(pinned["catalogHash"].is_string(), "{pinned}");
    let (status, skill) = http
        .post(
            "/api/skills",
            &json!({
                "name": "admission-probe",
                "description": "Probe skill that changes the prompt after admission",
                "instructions": "Probe.",
            }),
        )
        .await;
    assert_eq!(status, 200, "{skill}");
    let (_, after) = t1_http
        .invoke("exec.task", 1, json!({"mode": "reasoning"}))
        .await;
    assert_eq!(after["data"]["pinned"], pinned, "{after}");
    let (_, pending) = http
        .post(
            "/api/commands/v1/tasks",
            &admission(&uuid::Uuid::new_v4().to_string(), quiet.clone()),
        )
        .await;
    assert_eq!(
        pending["data"]["pinned"]["epochId"], pinned["epochId"],
        "admission in the same context keeps the bound prompt: {pending}"
    );
    rushdino_agent::conversation::ConversationManager::new(Arc::new(db.clone()))
        .reset_conversation(&c1)
        .await
        .expect("reset context without deleting task evidence");
    let (_, next) = http
        .post(
            "/api/commands/v1/tasks",
            &admission(&uuid::Uuid::new_v4().to_string(), quiet.clone()),
        )
        .await;
    assert_ne!(
        next["data"]["pinned"]["epochId"], pinned["epochId"],
        "admission after context reset pins the new prompt: {next}"
    );
    ev.record(
        "A28.epoch",
        "http",
        json!({"pinned": pinned, "pending": pending["data"]["pinned"], "next": next["data"]["pinned"]}),
    );

    // Atomic admission limit.
    let (status, limited) = http
        .post(
            "/api/commands/v1/tasks",
            &admission(
                &uuid::Uuid::new_v4().to_string(),
                json!({"projectId": p2, "conversationId": c2, "objective": "idle", "mode": "reasoning", "limits": {"maxAdmissions": 4}}),
            ),
        )
        .await;
    assert_eq!(status, 202, "{limited}");
    let t2 = limited["data"]["taskId"].as_str().unwrap().to_owned();
    let t2_deadline = limited["data"]["limits"]["deadlineAt"].clone();
    let t2_token = token(&limited);
    let replies = futures::future::join_all((0..8).map(|_| {
        let http = Http::task(port, &t2_token);
        async move {
            http.invoke(
                "artifact.put",
                1,
                json!({"content": "slot\n", "encoding": "utf8", "mimeType": "text/plain"}),
            )
            .await
        }
    }))
    .await;
    let admitted = replies.iter().filter(|(s, _)| *s == 200).count();
    ev.record(
        "A06.limit",
        "http",
        json!(replies
            .iter()
            .map(|(s, b)| json!({"status": s, "code": b["error"]["code"]}))
            .collect::<Vec<_>>()),
    );
    assert_eq!(admitted, 4, "{replies:?}");
    for (status, body) in replies.iter().filter(|(s, _)| *s != 200) {
        assert_eq!(*status, 409);
        assert_error(body, "limit_exceeded");
    }
    let (_, other_task) = Http::task(port, &t2_token)
        .post(
            "/api/commands/v1/invoke",
            &json!({"protocolVersion": 1, "commandId": "system.health", "contractVersion": 1,
                    "requestId": uuid::Uuid::new_v4().to_string(), "arguments": {}, "taskId": t1}),
        )
        .await;
    assert_error(&other_task, "task_not_found");

    // Live checks outrank pins: deadline expiry and run abort.
    let (_, short) = http
        .post(
            "/api/commands/v1/tasks",
            &admission(
                &uuid::Uuid::new_v4().to_string(),
                json!({"projectId": p2, "conversationId": c2, "objective": "idle", "mode": "reasoning", "limits": {"deadlineMs": 1500}}),
            ),
        )
        .await;
    let short_token = token(&short);
    tokio::time::sleep(Duration::from_millis(2000)).await;
    let (status, expired) = Http::task(port, &short_token)
        .invoke("system.health", 1, json!({}))
        .await;
    ev.record(
        "A28.expired",
        "http",
        json!({"status": status, "body": expired}),
    );
    assert_error(&expired, "task_inactive");
    assert_eq!(expired["error"]["details"]["state"], "expired");
    let (_, held) = http
        .post(
            "/api/commands/v1/tasks",
            &admission(
                &uuid::Uuid::new_v4().to_string(),
                json!({"projectId": p2, "conversationId": c2, "objective": "HOLD", "mode": "reasoning"}),
            ),
        )
        .await;
    let held_token = token(&held);
    let held_run = held["data"]["runId"].as_str().unwrap().to_owned();
    for _ in 0..100 {
        let (_, run) = http.get(&format!("/api/runs/{held_run}")).await;
        if run["state"] == "running" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let (status, aborted) = http
        .post(&format!("/api/runs/{held_run}/abort"), &json!({}))
        .await;
    assert_eq!(status, 200, "{aborted}");
    llm.hold.notify_waiters();
    let (_, cancelled) = Http::task(port, &held_token)
        .invoke("system.health", 1, json!({}))
        .await;
    ev.record("A28.aborted", "http", cancelled.clone());
    assert_error(&cancelled, "task_inactive");
    assert_eq!(cancelled["error"]["details"]["state"], "cancelled");

    // Project caps (#85) and the ledger (#81): one row per billable call.
    let p3 = create_project(&http, "gamma").await;
    let (status, capped) = http
        .send(
            "PATCH",
            &format!("/api/projects/{p3}"),
            Some(json!({"dailyUsdCap": 0.000001}).to_string().into_bytes()),
        )
        .await;
    assert_eq!(status, 200, "{capped}");
    let greedy =
        json!([{"commandId": "system.health", "contractVersion": 1, "arguments": {}}]).to_string();
    let (_, t5) = http
        .post(
            "/api/commands/v1/tasks",
            &admission(
                &uuid::Uuid::new_v4().to_string(),
                json!({"projectId": p3, "conversationId": "desktop", "objective": greedy, "mode": "reasoning"}),
            ),
        )
        .await;
    let t5_id = t5["data"]["taskId"].as_str().unwrap().to_owned();
    let t5_run = wait_run(&http, t5["data"]["runId"].as_str().unwrap()).await;
    ev.record("A28.project-cap", "http", t5_run.clone());
    assert_eq!(
        t5_run["state"], "failed",
        "second call is over the project cap: {t5_run}"
    );
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM spend_ledger WHERE origin = 'task' AND source_id = ?",
            &t5_id
        )
        .await,
        1
    );
    let (status, over) = http
        .post(
            "/api/commands/v1/tasks",
            &admission(
                &uuid::Uuid::new_v4().to_string(),
                json!({"projectId": p3, "conversationId": "desktop", "objective": "idle", "mode": "reasoning"}),
            ),
        )
        .await;
    ev.record(
        "A28.project-cap",
        "http",
        json!({"status": status, "body": over}),
    );
    assert_eq!(status, 409, "{over}");
    assert_error(&over, "budget_exceeded");

    // Plain project Activity (no Workflow, no task) is attributed too.
    let (status, plain) = http
        .post(
            "/api/runs",
            &json!({"message": "idle", "conversationId": "desktop", "projectId": p1}),
        )
        .await;
    assert_eq!(status, 200, "{plain}");
    wait_run(&http, plain["id"].as_str().unwrap()).await;
    let rows = sqlx::query(
        "SELECT l.origin, l.source_id, l.project_id, t.project_id AS task_project \
         FROM spend_ledger l LEFT JOIN command_tasks t ON t.id = l.source_id",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    let mut ledger = Vec::new();
    for row in &rows {
        let origin: String = row.get("origin");
        let project: Option<String> = row.get("project_id");
        ledger.push(json!({"origin": origin, "source": row.get::<Option<String>, _>("source_id"), "project": project}));
        match origin.as_str() {
            "task" => assert_eq!(project, row.get::<Option<String>, _>("task_project")),
            "inbox" => {
                assert_eq!(project.as_deref(), Some(p1.as_str()));
                assert_eq!(
                    row.get::<Option<String>, _>("source_id").as_deref(),
                    plain["id"].as_str()
                );
            }
            other => panic!("unexpected origin {other}"),
        }
    }
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM spend_ledger WHERE origin = 'task' AND source_id = ?",
            &t1
        )
        .await,
        7,
        "six tool turns and one answer, each charged once"
    );
    let (_, today) = http.get("/api/limits/today").await;
    let global: i64 = ["settled", "held", "released"]
        .iter()
        .map(|state| today["calls"][state].as_i64().unwrap())
        .sum();
    let projects: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM spend_ledger WHERE project_id IS NOT NULL")
            .fetch_one(&db)
            .await
            .unwrap();
    ev.record(
        "A28.ledger",
        "db",
        json!({"rows": ledger, "globalCalls": global, "projectCalls": projects}),
    );
    assert_eq!(
        global, projects,
        "every call belongs to one project, counted once"
    );
    assert!(global > 0);

    // Restart on the same database: pre-restart credentials stop working
    // and the operator renews live tasks through their admission receipts.
    let before_restart = count(
        &db,
        "SELECT COUNT(*) FROM runtime_runs WHERE conversation_id != ? AND COALESCE(source,'') != 'project_synthesis'",
        "",
    )
    .await;
    phases.push(db_counts(&db, "before-restart").await);
    server.stop().await;
    let config = rushdino_common::AppConfig::load_from_path(&home.join("config.toml")).unwrap();
    let server = start_server(home, config).await;
    let (status, revoked) = Http::task(port, &t2_token)
        .invoke("system.health", 1, json!({}))
        .await;
    ev.record(
        "A15.restart-revokes",
        "http",
        json!({"status": status, "body": revoked}),
    );
    assert_eq!(status, 401, "a restart revokes task credentials: {revoked}");
    let t1_renewed = support::renew(&http, home, &t1).await;
    let t2_renewed = support::renew(&http, home, &t2).await;
    let t1_http = Http::task(port, &t1_renewed);
    let (status, survived) = Http::task(port, &t2_renewed)
        .invoke(
            "artifact.put",
            1,
            json!({"content": "slot\n", "encoding": "utf8", "mimeType": "text/plain"}),
        )
        .await;
    ev.record(
        "A28.restart",
        "http",
        json!({"status": status, "body": survived}),
    );
    assert_eq!(status, 409, "{survived}");
    assert_error(&survived, "limit_exceeded");
    assert_eq!(survived["error"]["details"]["taskId"], t2);
    assert_eq!(survived["error"]["details"]["used"], 4);
    assert_eq!(survived["error"]["details"]["deadlineAt"], t2_deadline);
    let (status, still) = t1_http.invoke("catalog.list", 1, json!({})).await;
    assert_eq!(status, 200, "{still}");
    assert_eq!(still["trace"]["taskId"], t1);
    let (status, rejoined) = t1_http
        .invoke("exec.task", 1, json!({"mode": "reasoning"}))
        .await;
    assert_eq!(status, 200, "{rejoined}");
    assert_eq!(rejoined["data"]["limits"], receipt["data"]["limits"]);
    assert!(
        rejoined["data"]["consumed"]["admissions"].as_i64()
            > after["data"]["consumed"]["admissions"].as_i64()
    );
    let (status, _) = Http::task(port, &retry_token)
        .invoke("catalog.list", 1, json!({}))
        .await;
    assert_eq!(status, 401);
    let after_restart = count(
        &db,
        "SELECT COUNT(*) FROM runtime_runs WHERE conversation_id != ? AND COALESCE(source,'') != 'project_synthesis'",
        "",
    )
    .await;
    assert_eq!(
        before_restart, after_restart,
        "recovery duplicated an admitted task or Project execution"
    );
    phases.push(db_counts(&db, "after-restart").await);

    // Deleting a project keeps its history and ends its tasks' authority.
    let (status, deleted) = http
        .send("DELETE", &format!("/api/projects/{p2}"), None)
        .await;
    ev.record(
        "A27.project-deleted",
        "http",
        json!({"status": status, "body": deleted}),
    );
    assert_eq!(status, 200, "{deleted}");
    let (status, kept) = http.get(&format!("/api/conversations/{historical}")).await;
    assert_eq!(status, 200, "{kept}");
    assert_eq!(kept["projectId"], Value::Null);
    let (status, orphaned) = Http::task(port, &t2_renewed)
        .invoke("system.health", 1, json!({}))
        .await;
    ev.record(
        "A27.project-deleted",
        "http",
        json!({"status": status, "body": orphaned}),
    );
    assert_eq!(status, 409, "{orphaned}");
    assert_error(&orphaned, "task_inactive");
    assert_eq!(
        orphaned["error"]["details"]["reason"],
        "project_binding_removed"
    );

    // HMAC off: no operator exists to renew a credential, and a task
    // credential never reaches a legacy route or falls back to the secret.
    server.stop().await;
    let open_config = write_home(home, port, false, SECRET, Some(&llm_base));
    let _server = start_server(home, open_config).await;
    let (status, legacy) = t1_http.get("/api/config").await;
    assert_eq!(
        status, 403,
        "task credential on a legacy route with HMAC off: {legacy}"
    );
    let (status, admit) = t1_http
        .post(
            "/api/commands/v1/tasks",
            &admission(&uuid::Uuid::new_v4().to_string(), quiet.clone()),
        )
        .await;
    assert_eq!(status, 401, "{admit}");
    let (status, anonymous) = Http::new(port, None)
        .post(
            "/api/commands/v1/tasks",
            &admission(&uuid::Uuid::new_v4().to_string(), quiet.clone()),
        )
        .await;
    assert_eq!(status, 401, "{anonymous}");
    let (status, open_bogus) = Http::task(port, "rdtask_bogus")
        .invoke("system.health", 1, json!({}))
        .await;
    ev.record(
        "A28.no-fallback-hmac-off",
        "http",
        json!({"status": status, "body": open_bogus}),
    );
    assert_eq!(status, 401, "{open_bogus}");
    let (status, open_task) = t1_http.invoke("system.health", 1, json!({})).await;
    ev.record(
        "A15.hmac-off-revoked",
        "http",
        json!({"status": status, "body": open_task}),
    );
    assert_eq!(
        status, 401,
        "a pre-restart credential is refused: {open_task}"
    );
    let t1_request: String =
        sqlx::query_scalar("SELECT request_id FROM command_task_admissions WHERE task_id = ?")
            .bind(&t1)
            .fetch_one(&db)
            .await
            .unwrap();
    let (status, unrenewed) = http
        .get(&format!("/api/commands/v1/receipts/{t1_request}"))
        .await;
    assert_eq!(status, 401, "no operator renews with HMAC off: {unrenewed}");
    let (status, empty) = Http::task(port, "")
        .invoke("system.health", 1, json!({}))
        .await;
    ev.record(
        "A28.empty-token",
        "http",
        json!({"status": status, "body": empty}),
    );
    assert_eq!(
        status, 401,
        "an empty task token is still a task credential: {empty}"
    );
    assert_error(&empty, "unauthenticated");
    phases.push(db_counts(&db, "after-project-delete").await);

    // Redaction: no credential appears anywhere in the evidence.
    let transcript = redact(&ev.transcript());
    for canary in [
        SECRET,
        PROVIDER_KEY,
        &t1_token,
        &retry_token,
        &t2_token,
        &t1_renewed,
        &t2_renewed,
    ] {
        assert!(!transcript.contains(canary), "credential leaked");
    }
    for entry in &journal(client) {
        let text = entry.to_string();
        assert!(
            !text.contains("rdtask_") && !text.contains(SECRET),
            "{text}"
        );
    }
    let events: Vec<Value> = ev
        .events
        .iter()
        .map(|e| serde_json::from_str(&redact(&e.to_string())).unwrap())
        .collect();
    let manifest = json!({
        "scenario": "H05 task admission and request identity recovery (A01, A06, A15, A27, A28)",
        "commit": head_commit(),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "backends": {"process_supervisor": "sandbox_unavailable", "script_worker": "sandbox_unavailable"},
        "model": "recorded OpenAI-compatible stream (no live inference)",
        "catalogHash": pinned["catalogHash"],
        "catalogVersion": pinned["catalogVersion"],
        "modes": {"reasoning": "admitted", "observe": "unavailable", "auto": "unavailable"},
        "runtimeHome": "disposable tempdir, removed after the test",
        "restart": "same database, HMAC on then off",
        "events": events.len(),
    });
    let journals = json!({"operatorClient": journal(client), "unreachable": dead_journal});
    let dir = support::write_evidence(
        "task_admission",
        &manifest,
        &events,
        "cargo test -p rushdino-cli --test it task_admission:: -- --nocapture\n",
        &[
            (
                "journals.json",
                serde_json::to_string_pretty(&journals).unwrap() + "\n",
            ),
            (
                "db-counts.json",
                serde_json::to_string_pretty(&phases).unwrap() + "\n",
            ),
        ],
    );
    eprintln!("evidence: {}", dir.display());
}
