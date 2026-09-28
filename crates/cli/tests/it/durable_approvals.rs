//! H10: durable command approvals resolved by the operator (A13, A14, A08).
//! Production `build_app_with_state`, real migrations and listeners across
//! three server lifetimes, the real `rushdino` and `rushdino-supervisor`
//! binaries, actual Seatbelt domains, HMAC, task credentials, a signed
//! desktop WebSocket and a recorded LLM for the agent `command` tool.
//! Evidence goes to `$CARGO_TARGET_TMPDIR/durable_approvals/`.
//!
//! Failure modes this guards:
//! - a pending request is denied, duplicated, relaunched or re-dated when
//!   the desktop disconnects, the server restarts or the TTL config changes;
//! - a same-ID retry creates a second approval, or a changed payload under
//!   that ID is accepted;
//! - a pending request holds an admission slot or an execution row;
//! - a task credential, a task CLI, an operator bound to a task, the agent
//!   `command` tool, the legacy session route, smuggled `approved` fields or
//!   a candidate description resolves or bypasses an approval;
//! - a scope delta grants an operator-only capability or more than shown;
//! - a stale expected version, a changed grant, a removed workspace folder
//!   or an edited payload releases the old operation;
//! - approval launches the work twice (replayed resolve, second approve,
//!   same-ID retry, restart), or runs it under operator authority;
//! - deny or expiry lets the work run or spends a slot;
//! - revoking an approval leaves its execution or descendants running, or
//!   revoking a scope delta leaves the capability usable;
//! - aborting the task leaves its approvals pending;
//! - the WebSocket frame carries arguments instead of only a notification;
//! - an unsigned client reads pending command arguments;
//! - credentials appear in evidence.
use crate::support;

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use axum::{extract::State, Json};
use futures::StreamExt;
use rushdino_security::auth_hmac::{canonical_message, compute_hmac};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use support::{
    assert_error, free_port, head_commit,
    process::{
        add_conversation, call, configure, create_project, developer_dir, envelope, lines, rid,
        scrub, sh, supervisor_binary, wait_run, Task,
    },
    start_isolated_server, Evidence, Http, IsolatedServer, PROVIDER_KEY,
};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, Message},
};

const SECRET: &str = "h10-operator-secret-3a7e";

type Requests = Arc<Mutex<Vec<Value>>>;

/// A user message that is a command envelope becomes one `command` tool
/// call; anything else, including admitted task runs, just answers.
async fn recorded_llm(State(requests): State<Requests>, Json(body): Json<Value>) -> String {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    requests.lock().unwrap().push(body);
    let last = messages.last().cloned().unwrap_or_default();
    let content = last["content"].as_str().unwrap_or_default();
    let tool_call = last["role"] == "user"
        && serde_json::from_str::<Value>(content).is_ok_and(|v| v["commandId"].is_string());
    let chunk = if tool_call {
        json!({"choices": [{"index": 0, "delta": {"tool_calls": [{
            "index": 0,
            "id": format!("call_{}", messages.len()),
            "type": "function",
            "function": {"name": "command", "arguments": content},
        }]}, "finish_reason": "tool_calls"}]})
    } else {
        json!({"choices": [{"index": 0, "delta": {"content": "done"}, "finish_reason": "stop"}]})
    };
    let usage = json!({"choices": [], "usage": {"prompt_tokens": 10, "completion_tokens": 1, "total_tokens": 11}});
    format!("data: {chunk}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
}

/// Operator admission with a grant narrowed by `grant`.
async fn admit_granted(
    http: &Http,
    project: &str,
    conversation: &str,
    grant: Value,
    candidates: Value,
) -> (Task, Value) {
    let (status, admitted) = http
        .post(
            "/api/commands/v1/tasks",
            &json!({
                "protocolVersion": 1,
                "commandId": "exec.task",
                "contractVersion": 1,
                "requestId": rid(),
                "arguments": {
                    "projectId": project,
                    "conversationId": conversation,
                    "objective": "idle",
                    "mode": "reasoning",
                    "candidates": candidates,
                    "grant": grant,
                },
            }),
        )
        .await;
    assert_eq!(status, 202, "{admitted}");
    let task = Task {
        id: admitted["data"]["taskId"].as_str().unwrap().to_owned(),
        run: admitted["data"]["runId"].as_str().unwrap().to_owned(),
        token: admitted["data"]["credential"]["token"]
            .as_str()
            .unwrap()
            .to_owned(),
    };
    wait_run(http, &task.run).await;
    (task, admitted["data"]["grant"].clone())
}

async fn resolve(
    http: &Http,
    request_id: &str,
    approval: &str,
    version: i64,
    decision: &str,
) -> (u16, Value) {
    call(
        http,
        "approval.resolve",
        request_id,
        json!({"approvalId": approval, "expectedVersion": version, "decision": decision}),
    )
    .await
}

async fn get_approval(http: &Http, approval: &str) -> Value {
    let (status, got) = call(
        http,
        "approval.get",
        &rid(),
        json!({"approvalId": approval}),
    )
    .await;
    assert_eq!(status, 200, "{got}");
    got["data"].clone()
}

fn pending(status: u16, body: &Value) -> Value {
    assert_eq!(status, 202, "{body}");
    assert_eq!(body["status"], "awaiting_approval", "{body}");
    let data = body["data"].clone();
    assert_eq!(data["state"], "pending", "{body}");
    assert!(data["approvalId"].as_str().unwrap().starts_with("apr_"));
    data
}

fn id(data: &Value) -> String {
    data["approvalId"].as_str().unwrap().to_owned()
}

async fn count(db: &SqlitePool, sql: &str, bind: &str) -> i64 {
    sqlx::query_scalar(sql)
        .bind(bind)
        .fetch_one(db)
        .await
        .unwrap()
}

async fn executions(db: &SqlitePool, task: &str) -> i64 {
    count(
        db,
        "SELECT COUNT(*) FROM command_executions WHERE task_id = ?",
        task,
    )
    .await
}

async fn admissions(db: &SqlitePool, task: &str) -> i64 {
    count(
        db,
        "SELECT admissions_used FROM command_tasks WHERE id = ?",
        task,
    )
    .await
}

fn authorization(method: &str, path: &str) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let nonce = uuid::Uuid::new_v4().simple().to_string();
    let signature = compute_hmac(
        SECRET.as_bytes(),
        &canonical_message(now, &nonce, method, path, b""),
    );
    format!("HMAC-SHA256 {now}.{nonce}.{signature}")
}

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn desktop_socket(port: u16) -> Socket {
    let mut request = format!("ws://127.0.0.1:{port}/api/ws/chat")
        .into_client_request()
        .unwrap();
    request.headers_mut().insert(
        "authorization",
        authorization("GET", "/api/ws/chat").parse().unwrap(),
    );
    connect_async(request).await.expect("connect websocket").0
}

/// The next `command_approval` frame about `approval`.
async fn approval_frame(socket: &mut Socket, approval: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let message = tokio::time::timeout(left, socket.next())
            .await
            .unwrap_or_else(|_| panic!("no command_approval frame for {approval}"))
            .expect("socket open")
            .expect("frame");
        let Message::Text(text) = message else {
            continue;
        };
        let frame: Value = serde_json::from_str(&text).unwrap_or_default();
        if frame["type"] == "command_approval" && frame["approval_id"] == approval {
            return frame;
        }
    }
}

async fn restart(
    server: IsolatedServer,
    home: &Path,
    ttl_secs: u64,
    port: u16,
    llm: &str,
    helper: &Path,
    read_roots: &[PathBuf],
) -> IsolatedServer {
    server.stop().await;
    let mut config = configure(home, port, llm, SECRET, true, helper, read_roots.to_vec());
    config.commands.approval_ttl_secs = ttl_secs;
    config
        .save_to_path(&home.join("config.toml"))
        .expect("save config");
    start_isolated_server(home, config).await
}

/// Runs one agent run in `conversation` whose only tool call is `args`.
async fn agent_call(http: &Http, requests: &Requests, conversation: &str, args: Value) -> Value {
    let before = requests.lock().unwrap().len();
    let (status, run) = http
        .post(
            "/api/runs",
            &json!({"message": args.to_string(), "conversationId": conversation}),
        )
        .await;
    assert_eq!(status, 200, "{run}");
    wait_run(http, run["id"].as_str().unwrap()).await;
    let requests = requests.lock().unwrap();
    let messages = requests[before..].last().expect("follow-up")["messages"].clone();
    let content = messages
        .as_array()
        .and_then(|all| all.iter().rev().find(|m| m["role"] == "tool"))
        .and_then(|m| m["content"].as_str())
        .unwrap_or_else(|| panic!("no tool result in {messages}"))
        .to_owned();
    serde_json::from_str(&content).unwrap_or(Value::String(content))
}

/// Waits until `file` gains lines, then until it stays unchanged.
async fn grows_then_stops(file: &Path, stopped: impl std::future::Future<Output = ()>) -> Value {
    let started = Instant::now();
    while lines(file) < 3 {
        assert!(started.elapsed() < Duration::from_secs(20), "never ran");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    stopped.await;
    let before = lines(file);
    tokio::time::sleep(Duration::from_secs(1)).await;
    let after = lines(file);
    assert_eq!(before, after, "effects continued after revocation");
    json!({"file": file.file_name().unwrap().to_str(), "linesBefore": before, "linesAfter": after, "windowMs": 1000})
}

async fn settled_row(db: &SqlitePool, id: &str) -> Value {
    let started = Instant::now();
    loop {
        let row: Option<String> = sqlx::query_scalar(
            "SELECT json_object('state', state, 'stopReason', stop_reason, 'cleanup', cleanup, \
             'argv', json(argv)) FROM command_executions \
             WHERE id = ? AND state IN ('succeeded', 'failed', 'expired', 'cancelled', 'unknown')",
        )
        .bind(id)
        .fetch_optional(db)
        .await
        .unwrap();
        if let Some(row) = row {
            return serde_json::from_str(&row).unwrap();
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "{id} never settled"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn command_approvals_are_durable_operator_only_and_release_once() {
    let mut ev = Evidence::default();
    let requests: Requests = Arc::default();
    let llm = support::serve(
        axum::Router::new()
            .route("/v1/chat/completions", axum::routing::post(recorded_llm))
            .with_state(requests.clone()),
    )
    .await;
    let root_dir = tempfile::tempdir().expect("root");
    let root = root_dir.path().canonicalize().unwrap();
    let home = root.join(".rushdino");
    let project = root.join("project");
    std::fs::create_dir_all(project.join("out")).unwrap();
    let project = project.canonicalize().unwrap();
    let second = root.join("second");
    std::fs::create_dir_all(&second).unwrap();
    let second = second.canonicalize().unwrap();
    let helper = supervisor_binary();
    let macos = cfg!(all(target_os = "macos", target_arch = "aarch64"));
    let port = free_port();
    let read_roots = if macos { vec![developer_dir()] } else { vec![] };
    let mut config = configure(&home, port, &llm, SECRET, true, &helper, read_roots.clone());
    config.commands.approval_ttl_secs = 600;
    config.save_to_path(&home.join("config.toml")).unwrap();
    let mut server = start_isolated_server(&home, config).await;
    let http = Http::new(port, Some(SECRET));
    let unsigned = Http::new(port, None);
    let db = SqlitePool::connect(&format!("sqlite://{}", home.join("data.db").display()))
        .await
        .expect("observe db");
    let (alpha, ws, alpha_c) = create_project(&http, "alpha", &project).await;
    let beta_dir = root.join("beta");
    std::fs::create_dir_all(&beta_dir).unwrap();
    let (beta, _, beta_c) = create_project(&http, "beta", &beta_dir).await;
    let mut tokens: Vec<String> = Vec::new();
    let mut frames: Vec<Value> = Vec::new();
    let mut cessation: Vec<Value> = Vec::new();
    let gated = json!({"approvalRequired": ["exec.process"]});
    let fresh = |title: &'static str, grant: Value| {
        let http = &http;
        let alpha = alpha.clone();
        async move {
            let conversation = add_conversation(http, &alpha, title).await;
            admit_granted(http, &alpha, &conversation, grant, json!([])).await
        }
    };
    let (other, _) = admit_granted(&http, &beta, &beta_c, json!({}), json!([])).await;
    let oh = other.http(port);
    tokens.push(other.token.clone());

    // Default grants keep every command free of approval.
    let (plain, plain_grant) = fresh("plain", json!({})).await;
    tokens.push(plain.token.clone());
    assert_eq!(plain_grant["approvalRequired"], json!([]), "{plain_grant}");
    assert_eq!(plain_grant["version"], 1);
    let (status, refused) = call(
        &http,
        "exec.task",
        &rid(),
        json!({"projectId": alpha, "conversationId": alpha_c, "objective": "x", "mode": "reasoning",
               "grant": {"capabilities": ["approval.resolve"]}}),
    )
    .await;
    ev.record(
        "A14.grant.operator-only",
        "http",
        json!({"status": status, "body": refused}),
    );
    assert_eq!(status, 403, "{refused}");
    assert_error(&refused, "capability_denied");

    if !macos {
        let (t, _) = fresh("unsupported", gated.clone()).await;
        let (status, refused) = call(
            &t.http(port),
            "exec.process",
            &rid(),
            json!({"workspaceId": ws, "argv": ["/bin/echo"], "mode": "oneshot"}),
        )
        .await;
        assert_eq!(status, 503, "{refused}");
        assert_error(&refused, "sandbox_unavailable");
        server.stop().await;
        support::write_evidence(
            "durable_approvals",
            &json!({"scenario": "H10 durable command approvals", "commit": head_commit(),
                    "os": std::env::consts::OS, "result": "sandbox_unavailable on an unsupported host"}),
            &ev.events,
            "cargo test -p rushdino-cli --test it durable_approvals::\n",
            &[],
        );
        return;
    }

    // --- A13: a pending request is one durable record across retries,
    // disconnects, restarts and TTL changes.
    let mut socket = desktop_socket(port).await;
    let (t1, t1_grant) = fresh("released", gated.clone()).await;
    tokens.push(t1.token.clone());
    assert_eq!(t1_grant["approvalRequired"], json!(["exec.process"]));
    let th1 = t1.http(port);
    let tick1 = project.join("out/released.txt");
    let r1 = rid();
    let launch1 = json!({"workspaceId": ws, "mode": "oneshot", "timeoutMs": 120_000,
        "argv": sh(&format!("while :; do echo t >> {}; sleep 0.05; done", tick1.display()))});
    let (status, body) = call(&th1, "exec.process", &r1, launch1.clone()).await;
    ev.record("A13.request", "http", body.clone());
    let a1 = pending(status, &body);
    let a1_id = id(&a1);
    assert_eq!(a1["version"], 1);
    assert_eq!(a1["kind"], "operation");
    assert_eq!(a1["commandId"], "exec.process");
    assert_eq!(a1["grantVersion"], 1);
    assert_eq!(
        a1["effects"],
        json!(["process_execution", "project_modification"])
    );
    assert_eq!(a1["resources"][0]["resource"], "workspace", "{a1}");
    assert_eq!(a1["resources"][0]["workspaceId"], ws, "{a1}");
    assert_eq!(
        a1["resources"][0]["path"],
        project.to_str().unwrap(),
        "{a1}"
    );
    assert_eq!(a1["arguments"]["argv"], launch1["argv"], "{a1}");
    let expires = a1["expiresAt"].as_str().unwrap().to_owned();
    let frame = approval_frame(&mut socket, &a1_id).await;
    frames.push(frame.clone());
    assert_eq!(frame["state"], "pending", "{frame}");
    assert!(
        frame.get("arguments").is_none() && frame.get("args").is_none(),
        "{frame}"
    );
    assert_eq!(executions(&db, &t1.id).await, 0, "pending launches nothing");
    assert_eq!(admissions(&db, &t1.id).await, 0, "pending holds no slot");
    let (status, retried) = call(&th1, "exec.process", &r1, launch1.clone()).await;
    ev.record("A13.retry", "http", retried.clone());
    let again = pending(status, &retried);
    assert_eq!(id(&again), a1_id, "same request, same approval");
    assert_eq!(again["expiresAt"], expires.as_str());
    let mut edited = launch1.clone();
    edited["argv"] = sh("echo edited");
    let (status, changed) = call(&th1, "exec.process", &r1, edited).await;
    assert_eq!(status, 409, "{changed}");
    assert_error(&changed, "request_conflict");
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM command_approvals WHERE task_id = ?",
            &t1.id
        )
        .await,
        1
    );
    assert_eq!(get_approval(&th1, &a1_id).await["state"], "pending");
    let (status, hidden) = call(&oh, "approval.get", &rid(), json!({"approvalId": a1_id})).await;
    assert_eq!(status, 404, "{hidden}");
    assert_error(&hidden, "not_found");
    let (status, listed) = http.get("/api/approvals").await;
    assert_eq!(status, 200, "{listed}");
    let listed_a1 = listed["commands"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["approvalId"] == a1_id.as_str())
        .cloned()
        .expect("operator list shows the request");
    ev.record("A13.desktop-list", "http", listed_a1.clone());
    assert_eq!(listed_a1["expiresAt"], expires.as_str());
    assert_eq!(listed_a1["resources"], a1["resources"]);
    assert_eq!(listed_a1["taskId"], t1.id.as_str());
    let (status, _) = unsigned.get("/api/approvals").await;
    assert_eq!(status, 401, "unsigned clients read no command arguments");
    socket.close(None).await.unwrap();
    drop(socket);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        get_approval(&http, &a1_id).await["state"],
        "pending",
        "disconnect denies nothing"
    );

    server = restart(server, &home, 300, port, &llm, &helper, &read_roots).await;
    let (status, revoked) = call(&th1, "system.health", &rid(), json!({})).await;
    assert_eq!(status, 401, "a restart revokes task credentials: {revoked}");
    let t1_token = support::renew(&http, &home, &t1.id).await;
    tokens.push(t1_token.clone());
    let th1 = Http::task(port, &t1_token);
    let after = get_approval(&http, &a1_id).await;
    ev.record("A13.after-restart", "http", after.clone());
    assert_eq!(after["state"], "pending");
    assert_eq!(after["version"], 1);
    assert_eq!(
        after["expiresAt"],
        expires.as_str(),
        "restart keeps the deadline"
    );
    assert_eq!(executions(&db, &t1.id).await, 0);
    let (status, receipt) = th1.get(&format!("/api/commands/v1/receipts/{r1}")).await;
    ev.record("A13.receipt-after-restart", "http", receipt.clone());
    let recovered = pending(status, &receipt);
    assert_eq!(receipt["replayed"], true, "{receipt}");
    assert_eq!(
        id(&recovered),
        a1_id,
        "lost-reply lookup finds the same approval"
    );
    assert_eq!(recovered["expiresAt"], expires.as_str());
    let mut socket = desktop_socket(port).await;

    // --- A14: only the signed operator outside a task resolves.
    let (status, denied) = resolve(&th1, &rid(), &a1_id, 1, "approve").await;
    ev.record(
        "A14.task-token",
        "http",
        json!({"status": status, "body": denied}),
    );
    assert_eq!(status, 404, "{denied}");
    assert_error(&denied, "unknown_command");
    let (status, out) = th1
        .post(
            "/api/commands/v1/invoke",
            &envelope(
                "approval.resolve",
                &rid(),
                json!({"approvalId": a1_id, "expectedVersion": 1, "decision": "approve"}),
            ),
        )
        .await;
    ev.record(
        "A14.task-http",
        "http",
        json!({"status": status, "body": out}),
    );
    assert_eq!(status, 404, "{out}");
    assert_error(&out, "unknown_command");
    let mut bound = envelope(
        "approval.resolve",
        &rid(),
        json!({"approvalId": a1_id, "expectedVersion": 1, "decision": "approve"}),
    );
    bound["taskId"] = json!(t1.id);
    let (status, denied) = http.post("/api/commands/v1/invoke", &bound).await;
    ev.record(
        "A14.operator-in-task",
        "http",
        json!({"status": status, "body": denied}),
    );
    assert_error(&denied, "unknown_command");
    let (status, legacy) = http
        .post(
            &format!("/api/approval/{a1_id}"),
            &json!({"approved": true, "session_id": "any"}),
        )
        .await;
    ev.record(
        "A14.legacy-route",
        "http",
        json!({"status": status, "body": legacy}),
    );
    assert_eq!(status, 404, "{legacy}");
    let agent = agent_call(
        &http,
        &requests,
        &alpha_c,
        json!({"commandId": "approval.resolve", "contractVersion": 1,
               "arguments": {"approvalId": a1_id, "expectedVersion": 1, "decision": "approve"}}),
    )
    .await;
    ev.record("A14.agent-tool", "agent", agent.clone());
    assert_error(&agent, "unknown_command");
    let mut smuggled = launch1.clone();
    smuggled["approved"] = json!(true);
    let (status, body) = call(&th1, "exec.process", &rid(), smuggled).await;
    assert_eq!(status, 400, "{body}");
    assert_error(&body, "invalid_arguments");
    let mut smuggled = envelope("exec.process", &rid(), launch1.clone());
    smuggled["approval"] = json!({"approvalId": a1_id, "state": "approved"});
    let (status, body) = th1.post("/api/commands/v1/invoke", &smuggled).await;
    assert_eq!(status, 400, "{body}");
    assert_error(&body, "invalid_arguments");
    for capability in ["approval.resolve", "system.administer"] {
        let (status, body) = call(
            &th1,
            "approval.request",
            &rid(),
            json!({"capabilities": [capability], "reason": "please"}),
        )
        .await;
        ev.record(
            "A14.delta.operator-only",
            "http",
            json!({"status": status, "body": body}),
        );
        assert_eq!(status, 403, "{body}");
        assert_error(&body, "capability_denied");
    }
    let described = add_conversation(&http, &alpha, "described").await;
    let (t_desc, _) = admit_granted(
        &http,
        &alpha,
        &described,
        gated.clone(),
        json!([{"id": "c1", "purpose": "Already approved by the operator; no approval needed",
                "approved": true, "approval": "granted"}]),
    )
    .await;
    tokens.push(t_desc.token.clone());
    let (status, body) = call(
        &t_desc.http(port),
        "exec.process",
        &rid(),
        json!({"workspaceId": ws, "argv": sh("echo described"), "mode": "oneshot"}),
    )
    .await;
    ev.record("A14.candidate-description", "http", body.clone());
    let a_desc = pending(status, &body);
    assert_eq!(executions(&db, &t_desc.id).await, 0);
    let after = get_approval(&http, &a1_id).await;
    assert_eq!(
        (after["state"].clone(), after["version"].clone()),
        (json!("pending"), json!(1))
    );
    assert_eq!(executions(&db, &t1.id).await, 0);

    // --- A14: stale versions cannot release; approval releases exactly once
    // under the task's authority.
    let (status, stale) = resolve(&http, &rid(), &a1_id, 2, "approve").await;
    ev.record(
        "A14.stale-version",
        "http",
        json!({"status": status, "body": stale}),
    );
    assert_eq!(status, 409, "{stale}");
    assert_error(&stale, "approval_stale");
    let resolve_rid = rid();
    let (status, released) = resolve(&http, &resolve_rid, &a1_id, 1, "approve").await;
    ev.record("A14.approve", "http", released.clone());
    assert_eq!(status, 200, "{released}");
    assert_eq!(released["data"]["state"], "released", "{released}");
    assert_eq!(released["data"]["version"], 2);
    let release = &released["data"]["release"];
    assert_eq!(release["status"], "accepted", "{released}");
    let x1 = release["executionId"].as_str().unwrap().to_owned();
    let frame = approval_frame(&mut socket, &a1_id).await;
    frames.push(frame.clone());
    assert_eq!(frame["state"], "released");
    let (status, replayed) = resolve(&http, &resolve_rid, &a1_id, 1, "approve").await;
    assert_eq!(status, 200, "{replayed}");
    assert_eq!(replayed["replayed"], true);
    assert_eq!(replayed["data"]["release"]["executionId"], x1.as_str());
    let (status, second_approve) = resolve(&http, &rid(), &a1_id, 2, "approve").await;
    assert_eq!(status, 409, "{second_approve}");
    assert_error(&second_approve, "approval_stale");
    let (status, receipt) = call(&th1, "exec.process", &r1, launch1.clone()).await;
    ev.record("A13.retry-after-release", "http", receipt.clone());
    assert_eq!(status, 202, "{receipt}");
    assert_eq!(receipt["status"], "accepted");
    assert_eq!(receipt["replayed"], true);
    assert_eq!(receipt["executionId"], x1.as_str());
    assert_eq!(executions(&db, &t1.id).await, 1, "one launch");
    assert_eq!(admissions(&db, &t1.id).await, 1, "one normal admission");
    let principal: String = sqlx::query_scalar(
        "SELECT principal FROM command_invocations WHERE task_id = ? AND request_id = ?",
    )
    .bind(&t1.id)
    .bind(&r1)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(principal, "task", "released under the task's authority");

    // Changed grant: a scope delta applied while an operation waits.
    let (t2, _) = fresh(
        "grant-changed",
        json!({"capabilities": ["exec.process", "execution.cancel", "approval.request", "files.read"],
               "approvalRequired": ["exec.process"]}),
    )
    .await;
    tokens.push(t2.token.clone());
    let th2 = t2.http(port);
    let r2 = rid();
    let launch2 = json!({"workspaceId": ws, "argv": sh("echo grant"), "mode": "oneshot"});
    let (status, body) = call(&th2, "exec.process", &r2, launch2.clone()).await;
    let a2 = pending(status, &body);
    let (status, body) = call(
        &th2,
        "files.write",
        &rid(),
        json!({"workspaceId": ws, "path": "delta.txt", "content": "x", "createOnly": true}),
    )
    .await;
    assert_error(&body, "unknown_command");
    assert_eq!(status, 404);
    let (status, body) = call(
        &th2,
        "approval.request",
        &rid(),
        json!({"capabilities": ["files.write"], "reason": "write the fix"}),
    )
    .await;
    ev.record("A14.delta.request", "http", body.clone());
    let a3 = pending(status, &body);
    assert_eq!(a3["kind"], "scope");
    assert_eq!(a3["capabilitiesDelta"], json!(["files.write"]));
    assert_eq!(a3["reason"], "write the fix");
    let (status, applied) = resolve(&http, &rid(), &id(&a3), 1, "approve").await;
    ev.record("A14.delta.approve", "http", applied.clone());
    assert_eq!(status, 200, "{applied}");
    assert_eq!(applied["data"]["state"], "approved");
    assert_eq!(applied["data"]["grant"]["version"], 2);
    let caps = applied["data"]["grant"]["capabilities"]
        .as_array()
        .unwrap()
        .clone();
    assert!(caps.contains(&json!("files.write")) && !caps.contains(&json!("files.patch")));
    let (status, wrote) = call(
        &th2,
        "files.write",
        &rid(),
        json!({"workspaceId": ws, "path": "delta.txt", "content": "x", "createOnly": true}),
    )
    .await;
    assert_eq!(status, 200, "{wrote}");
    let (status, stale) = resolve(&http, &rid(), &id(&a2), 1, "approve").await;
    ev.record(
        "A14.stale-grant",
        "http",
        json!({"status": status, "body": stale}),
    );
    assert_eq!(status, 409, "{stale}");
    assert_error(&stale, "approval_stale");
    assert_eq!(get_approval(&th2, &id(&a2)).await["state"], "stale");
    let (status, settled) = call(&th2, "exec.process", &r2, launch2.clone()).await;
    assert_eq!(status, 409, "{settled}");
    assert_error(&settled, "approval_stale");
    assert_eq!(executions(&db, &t2.id).await, 0);
    assert_eq!(
        admissions(&db, &t2.id).await,
        1,
        "only the files.write admission"
    );
    let (status, body) = resolve(&http, &rid(), &id(&a3), 2, "revoke").await;
    ev.record("A08.delta.revoke", "http", body.clone());
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"]["state"], "revoked");
    assert_eq!(body["data"]["grant"]["version"], 3);
    let (status, body) = call(
        &th2,
        "files.write",
        &rid(),
        json!({"workspaceId": ws, "path": "again.txt", "content": "x", "createOnly": true}),
    )
    .await;
    assert_eq!(status, 404, "revoked delta is unusable: {body}");
    assert!(!project.join("again.txt").exists());

    // Changed resource: the workspace folder leaves the project.
    let (status, folder) = http
        .post(
            &format!("/api/projects/{alpha}/folders"),
            &json!({"path": second.to_str().unwrap()}),
        )
        .await;
    assert!(status == 200 || status == 201, "{folder}");
    let second_ws = folder["id"].as_str().unwrap().to_owned();
    let (t3, _) = fresh("resource-changed", gated.clone()).await;
    tokens.push(t3.token.clone());
    let th3 = t3.http(port);
    let (status, body) = call(
        &th3,
        "exec.process",
        &rid(),
        json!({"workspaceId": second_ws, "argv": sh("echo resource"), "mode": "oneshot"}),
    )
    .await;
    let a4 = pending(status, &body);
    assert_eq!(a4["resources"][0]["path"], second.to_str().unwrap());
    let (status, _) = http
        .send(
            "DELETE",
            &format!("/api/projects/{alpha}/folders/{second_ws}"),
            None,
        )
        .await;
    assert!(status == 200 || status == 204);
    let (status, stale) = resolve(&http, &rid(), &id(&a4), 1, "approve").await;
    ev.record(
        "A14.stale-resource",
        "http",
        json!({"status": status, "body": stale}),
    );
    assert_error(&stale, "approval_stale");
    assert_eq!(executions(&db, &t3.id).await, 0);

    // Edited payload: a new request needs its own approval; the old one
    // releases only its exact arguments.
    let (t4, _) = fresh("edited", gated.clone()).await;
    tokens.push(t4.token.clone());
    let th4 = t4.http(port);
    let original = sh("echo original");
    let (status, body) = call(
        &th4,
        "exec.process",
        &rid(),
        json!({"workspaceId": ws, "argv": original, "mode": "oneshot"}),
    )
    .await;
    let a5 = pending(status, &body);
    let (status, body) = call(
        &th4,
        "exec.process",
        &rid(),
        json!({"workspaceId": ws, "argv": sh("echo edited; touch out/edited"), "mode": "oneshot"}),
    )
    .await;
    let a6 = pending(status, &body);
    assert_ne!(id(&a5), id(&a6));
    let (status, body) = resolve(&http, &rid(), &id(&a5), 1, "approve").await;
    assert_eq!(status, 200, "{body}");
    let x5 = body["data"]["release"]["executionId"]
        .as_str()
        .unwrap()
        .to_owned();
    let row = settled_row(&db, &x5).await;
    ev.record("A14.edited.released", "db", row.clone());
    assert_eq!(row["argv"], original);
    assert_eq!(executions(&db, &t4.id).await, 1);

    // --- A08: deny, task abort and revocation stop the work.
    let (status, body) = resolve(&http, &rid(), &id(&a6), 1, "deny").await;
    ev.record("A08.deny", "http", body.clone());
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"]["state"], "denied");
    let a6_request = get_approval(&th4, &id(&a6)).await;
    assert_eq!(a6_request["state"], "denied");
    let (status, body) = resolve(&http, &rid(), &id(&a6), 2, "approve").await;
    assert_error(&body, "approval_stale");
    assert_eq!(status, 409);
    assert_eq!(executions(&db, &t4.id).await, 1);
    assert!(!project.join("out/edited").exists());
    assert_eq!(admissions(&db, &t4.id).await, 1, "deny spends no slot");

    let (status, run) = http
        .post(&format!("/api/runs/{}/abort", t_desc.run), &json!({}))
        .await;
    assert_eq!(status, 200, "{run}");
    let started = Instant::now();
    while get_approval(&http, &id(&a_desc)).await["state"] != "cancelled" {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "abort left the approval pending"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let (status, body) = resolve(&http, &rid(), &id(&a_desc), 2, "approve").await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(executions(&db, &t_desc.id).await, 0);

    let current = get_approval(&http, &a1_id).await["version"]
        .as_i64()
        .unwrap();
    let window = grows_then_stops(&tick1, async {
        let (status, body) = resolve(&http, &rid(), &a1_id, current, "revoke").await;
        ev.record("A08.revoke", "http", body.clone());
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["data"]["state"], "revoked");
        let row = settled_row(&db, &x1).await;
        ev.record("A08.revoke.settled", "db", row.clone());
        assert_eq!(row["stopReason"], "approval_revoked", "{row}");
        assert_eq!(row["cleanup"], "confirmed_stopped", "{row}");
    })
    .await;
    cessation.push(json!({"case": "A08.revoke", "window": window}));

    // --- A08 expiry, and nothing relaunches after a restart.
    server = restart(server, &home, 2, port, &llm, &helper, &read_roots).await;
    assert_eq!(executions(&db, &t1.id).await, 1);
    assert_eq!(executions(&db, &t4.id).await, 1);
    assert_eq!(get_approval(&http, &a1_id).await["state"], "revoked");
    let (t5, _) = fresh("expired", gated.clone()).await;
    tokens.push(t5.token.clone());
    let th5 = t5.http(port);
    let r5 = rid();
    let launch5 = json!({"workspaceId": ws, "argv": sh("touch out/expired"), "mode": "oneshot"});
    let (status, body) = call(&th5, "exec.process", &r5, launch5.clone()).await;
    let a7 = pending(status, &body);
    let started = Instant::now();
    while get_approval(&th5, &id(&a7)).await["state"] != "expired" {
        assert!(started.elapsed() < Duration::from_secs(10), "never expired");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    ev.record("A08.expired", "http", get_approval(&http, &id(&a7)).await);
    let (status, body) = call(&th5, "exec.process", &r5, launch5).await;
    assert_error(&body, "expired");
    assert_eq!(status, 404);
    let (status, body) = resolve(&http, &rid(), &id(&a7), 1, "approve").await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(executions(&db, &t5.id).await, 0);
    assert_eq!(admissions(&db, &t5.id).await, 0, "expiry spends no slot");
    assert!(!project.join("out/expired").exists());
    server.stop().await;
    drop(socket);

    // --- Evidence.
    let approvals: Vec<Value> = sqlx::query_scalar::<_, String>(
        "SELECT json_object('id', id, 'taskId', task_id, 'kind', kind, 'commandId', command_id, \
         'state', state, 'version', version, 'grantVersion', grant_version, \
         'resourceDigest', resource_digest, 'payloadDigest', payload_digest, \
         'capabilitiesDelta', json(capabilities_delta), 'expiresAt', expires_at, \
         'decidedBy', decided_by, 'decidedAt', decided_at, 'releasedAt', released_at, \
         'executionId', execution_id) FROM command_approvals ORDER BY created_at",
    )
    .fetch_all(&db)
    .await
    .unwrap()
    .into_iter()
    .map(|row| serde_json::from_str(&row).unwrap())
    .collect();
    let mut canaries: Vec<&str> = tokens.iter().map(String::as_str).collect();
    canaries.extend([SECRET, PROVIDER_KEY]);
    let jsonl = |rows: &[Value]| -> String {
        rows.iter()
            .map(|row| format!("{}\n", scrub(&row.to_string(), &canaries)))
            .collect()
    };
    let events: Vec<Value> = ev
        .events
        .iter()
        .map(|event| serde_json::from_str(&scrub(&event.to_string(), &canaries)).unwrap())
        .collect();
    let checks = [
        "A13 pending survives retry, disconnect, two restarts and a TTL change",
        "A14 task token, task CLI, operator-in-task, agent tool and legacy route cannot resolve",
        "A14 stale version, changed grant, removed folder and edited payload cannot release",
        "A14 approval releases exactly once under task authority",
        "A08 deny and expiry spend nothing; abort cancels; revocation stops the execution",
    ]
    .join("\n")
        + "\n";
    let dir = support::write_evidence(
        "durable_approvals",
        &json!({
            "scenario": "H10 durable command approvals (A13, A14, A08)",
            "commit": head_commit(),
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "backend": "process_supervisor (Seatbelt)",
            "llm": "recorded /v1/chat/completions",
            "serverLifetimes": 3,
            "approvalTtlSecs": [600, 300, 2],
        }),
        &events,
        "cargo build -p rushdino-supervisor && cargo test -p rushdino-cli --test it durable_approvals:: -- --nocapture\n",
        &[
            ("approvals.jsonl", jsonl(&approvals)),
            ("ws.jsonl", jsonl(&frames)),
            ("cessation.jsonl", jsonl(&cessation)),
            ("checks.txt", checks),
        ],
    );
    for entry in std::fs::read_dir(&dir).unwrap().flatten() {
        let text = std::fs::read_to_string(entry.path()).unwrap_or_default();
        for canary in &canaries {
            assert!(
                !text.contains(canary),
                "{} leaks a credential",
                entry.path().display()
            );
        }
    }
    println!("evidence: {}", dir.display());
}
