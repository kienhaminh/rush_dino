//! H03 command discovery across the three adapters: the real `rushdino` CLI,
//! signed HTTP routes, and the agent `command` tool driven by a recorded LLM
//! through `POST /api/runs`. Production `build_app_with_state`, real
//! migrations and HMAC auth; nothing below the HTTP seam is mocked.
//! Evidence goes to `$CARGO_TARGET_TMPDIR/command_discovery/`.
//!
//! Failure modes this guards:
//! - adapters return different envelopes, codes or data for the same read;
//! - CLI stdout carries diagnostics or more than one JSON document;
//! - help, catalog contracts and JEV descriptions drift apart;
//! - a scope from the ADR table is missing, or a reserved/backend-unavailable
//!   command is listed by default, gets a candidate description, or executes;
//! - an unknown protocol/contract version is silently reinterpreted;
//! - catalog hashes change between runtimes or callers, or visibility is not
//!   scoped (agents see operator-only commands or administration fields);
//! - a cursor from another view is honoured instead of a typed error;
//! - command routes answer without operator authentication when HMAC is off;
//! - the CLI merges typed flags with `--args-file`, sends a file path instead
//!   of its parsed content, needs the server to reject local input errors, or
//!   maps outcomes onto the wrong exit code (0, 2–7);
//! - credentials leak into any output.
use crate::support;

use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex},
};

use axum::{
    extract::State,
    http::StatusCode,
    routing::{any, post},
    Json, Router,
};
use serde_json::{json, Value};
use support::{
    assert_error, cli, free_port, head_commit, ids, serve, start_server, write_home, Evidence,
    Http, PROVIDER_KEY,
};

const SECRET: &str = "canary-operator-secret-5f1c9b";
const VOLATILE: [&str; 3] = ["requestId", "invocationId", "trace"];
const ADR_SCOPES: [&str; 21] = [
    "catalog",
    "files",
    "workspace",
    "exec",
    "execution",
    "artifact",
    "project",
    "workflow",
    "playbook",
    "agent",
    "coding_agent",
    "environment",
    "conversation",
    "memory",
    "web",
    "browser",
    "media",
    "cron",
    "skill",
    "system",
    "machine",
];

type Requests = Arc<Mutex<Vec<Value>>>;

/// Recorded LLM: each user message is the `command` tool's arguments.
async fn recorded_llm(State(requests): State<Requests>, Json(body): Json<Value>) -> String {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    requests.lock().unwrap().push(body);
    let last = messages.last().cloned().unwrap_or_default();
    let chunk = if last["role"] == "tool" {
        json!({"choices": [{"index": 0, "delta": {"content": "done"}, "finish_reason": "stop"}]})
    } else {
        json!({"choices": [{"index": 0, "delta": {"tool_calls": [{
            "index": 0,
            "id": format!("call_{}", messages.len()),
            "type": "function",
            "function": {"name": "command", "arguments": last["content"].as_str().unwrap_or("{}")},
        }]}, "finish_reason": "tool_calls"}]})
    };
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

struct Agent {
    http: Http,
    requests: Requests,
    conversation: String,
}

impl Agent {
    /// Runs one assistant run whose only tool call is `command` with `args`.
    async fn call(&self, args: Value) -> Value {
        let before = self.requests.lock().unwrap().len();
        let (status, run) = self
            .http
            .post(
                "/api/runs",
                &json!({"message": args.to_string(), "conversationId": self.conversation}),
            )
            .await;
        assert_eq!(status, 200, "{run}");
        let run_id = run["id"].as_str().expect("run id").to_owned();
        let (status, waited) = self
            .http
            .get(&format!(
                "/api/runs/{run_id}/wait?timeoutMs=30000&requireTerminal=true"
            ))
            .await;
        assert_eq!(status, 200, "{waited}");
        let requests = self.requests.lock().unwrap();
        let messages =
            requests[before..].last().expect("follow-up llm request")["messages"].clone();
        let content = messages
            .as_array()
            .and_then(|all| all.iter().rev().find(|m| m["role"] == "tool"))
            .and_then(|m| m["content"].as_str())
            .unwrap_or_else(|| panic!("no tool result in {messages}"))
            .to_owned();
        serde_json::from_str(&content)
            .unwrap_or_else(|_| panic!("tool result is an envelope: {content}"))
    }
}

/// Canned responses that exercise the CLI's wire and exit mapping.
async fn capture(State(bodies): State<Requests>, body: String) -> (StatusCode, String) {
    let parsed: Value = serde_json::from_str(&body).unwrap_or(Value::String(body.clone()));
    bodies.lock().unwrap().push(parsed.clone());
    let envelope = |status: &str, error: Value| {
        json!({
            "protocolVersion": 1, "commandId": parsed["commandId"], "contractVersion": 1,
            "requestId": parsed["requestId"], "invocationId": "inv-canned", "executionId": null,
            "status": status, "data": null, "error": error, "artifacts": [], "operationOutcomes": [],
            "truncated": false, "replayed": false, "eventCursor": null, "trace": null,
        })
        .to_string()
    };
    match parsed["arguments"]["scope"].as_str() {
        Some("pending") => (StatusCode::ACCEPTED, envelope("accepted", Value::Null)),
        Some("failing") => (
            StatusCode::INTERNAL_SERVER_ERROR,
            envelope(
                "failed",
                json!({"code": "execution_failed", "message": "canned", "details": {}, "recovery": "inspect_state"}),
            ),
        ),
        Some("plain401") => (
            StatusCode::UNAUTHORIZED,
            "missing Authorization header".into(),
        ),
        Some("plain502") => (StatusCode::BAD_GATEWAY, "bad gateway".into()),
        _ => (StatusCode::OK, envelope("succeeded", json!(null))),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn documented_commands_are_discoverable_through_cli_http_and_agent_tool() {
    let mut evidence = Evidence::default();
    let requests: Requests = Arc::default();
    let llm = serve(
        Router::new()
            .route("/v1/chat/completions", post(recorded_llm))
            .with_state(requests.clone()),
    )
    .await;

    let home_dir = tempfile::tempdir().expect("home");
    let home = home_dir.path();
    let port = free_port();
    let config = write_home(home, port, true, SECRET, Some(&llm));
    start_server(home, config).await;
    let http = Http::new(port, Some(SECRET));
    let (status, conversation) = http
        .post("/api/conversations", &json!({"title": "command discovery"}))
        .await;
    assert_eq!(status, 200, "{conversation}");
    let agent = Agent {
        http: Http::new(port, Some(SECRET)),
        requests: requests.clone(),
        conversation: conversation["id"]
            .as_str()
            .expect("conversation id")
            .to_owned(),
    };

    // A01: the same authorized read is equivalent across adapters.
    let args = [
        "catalog",
        "describe",
        "--command-id",
        "system.health",
        "--json",
    ];
    let cli_describe = cli(home, &args).await;
    evidence.cli("A01.describe", &args, &cli_describe);
    assert_eq!(cli_describe.code, 0, "{}", cli_describe.stderr);
    let cli_describe = cli_describe.envelope();
    let (status, http_describe) = http.get("/api/commands/v1/catalog/system.health").await;
    evidence.record(
        "A01.describe",
        "http",
        json!({"status": status, "body": http_describe}),
    );
    assert_eq!(status, 200, "{http_describe}");
    let tool_describe = agent
        .call(json!({"commandId": "catalog.describe", "contractVersion": 1, "arguments": {"commandId": "system.health"}}))
        .await;
    evidence.record("A01.describe", "tool", tool_describe.clone());
    assert_eq!(cli_describe["status"], "succeeded");
    assert_eq!(cli_describe["commandId"], "catalog.describe");
    assert_eq!(stable_(&cli_describe), stable_(&http_describe));
    assert_eq!(stable_(&cli_describe), stable_(&tool_describe));

    let args = ["system", "health", "--json"];
    let cli_health = cli(home, &args).await;
    evidence.cli("A01.health", &args, &cli_health);
    assert_eq!(cli_health.code, 0, "{}", cli_health.stderr);
    let request_id = cli_health.envelope()["requestId"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        cli_health.stderr.contains(&request_id),
        "request id on stderr: {}",
        cli_health.stderr
    );
    let (status, http_health) = http.invoke("system.health", 1, json!({})).await;
    evidence.record(
        "A01.health",
        "http",
        json!({"status": status, "body": http_health}),
    );
    assert_eq!(status, 200);
    let tool_health = agent
        .call(json!({"commandId": "system.health", "contractVersion": 1, "arguments": {}}))
        .await;
    evidence.record("A01.health", "tool", tool_health.clone());
    assert_eq!(stable_(&cli_health.envelope()), stable_(&http_health));
    assert_eq!(stable_(&http_health), stable_(&tool_health));
    let backends = http_health["data"]["backends"]
        .as_array()
        .expect("backends");
    let supervisor = backends
        .iter()
        .find(|b| b["name"] == "process_supervisor")
        .expect("process supervisor backend");
    assert_eq!(supervisor["available"], false, "{supervisor}");
    assert_eq!(supervisor["reason"], "sandbox_unavailable", "{supervisor}");

    let args = ["system", "status"];
    let cli_status = cli(home, &args).await;
    evidence.cli("A01.status", &args, &cli_status);
    assert_eq!(cli_status.code, 0, "{}", cli_status.stderr);
    let (_, http_status) = http.invoke("system.status", 1, json!({})).await;
    let tool_status = agent
        .call(json!({"commandId": "system.status", "contractVersion": 1, "arguments": {}}))
        .await;
    evidence.record("A01.status", "http", http_status.clone());
    evidence.record("A01.status", "tool", tool_status.clone());
    assert_eq!(stable_(&cli_status.envelope()), stable_(&http_status));
    assert!(
        http_status["data"]["administration"].is_object(),
        "{http_status}"
    );
    assert_eq!(tool_status["status"], "succeeded", "{tool_status}");
    assert!(
        tool_status["data"].get("administration").is_none(),
        "{tool_status}"
    );
    assert_eq!(
        tool_status["data"]["catalogHash"], http_status["data"]["catalogHash"],
        "same registry for every caller"
    );

    // One semantic source: help, contract and JEV description.
    let (_, describe_describe) = http.get("/api/commands/v1/catalog/catalog.describe").await;
    let data = &describe_describe["data"];
    let contract = &data["contract"];
    let help = cli(home, &["catalog", "describe", "--help"]).await;
    evidence.cli("A02.help", &["catalog", "describe", "--help"], &help);
    assert_eq!(help.code, 0, "{}", help.stderr);
    assert_eq!(help.stdout, data["help"].as_str().expect("help"));
    let candidate = data["candidate"]["description"]
        .as_str()
        .expect("candidate description");
    let mut semantic: Vec<&str> = vec![contract["purpose"].as_str().unwrap()];
    for field in [
        "fits",
        "doesNotFit",
        "effects",
        "preconditions",
        "completionSignals",
    ] {
        for item in contract[field]
            .as_array()
            .unwrap_or_else(|| panic!("{field}"))
        {
            semantic.push(item.as_str().unwrap_or_else(|| panic!("{field} strings")));
        }
    }
    semantic.push(contract["recovery"].as_str().expect("recovery"));
    for resource in contract["resources"].as_array().expect("resources") {
        semantic.push(resource["selector"].as_str().expect("selector"));
    }
    for text in &semantic {
        assert!(help.stdout.contains(text), "help has {text:?}");
        assert!(candidate.contains(text), "JEV description has {text:?}");
    }
    for example in contract["examples"].as_array().expect("examples") {
        let line = example["cli"].as_str().expect("example cli line");
        assert!(help.stdout.contains(line), "help has example {line:?}");
    }
    let scope_help = cli(home, &["catalog", "--help"]).await;
    let (_, scope_describe) = http
        .invoke("catalog.describe", 1, json!({"scope": "catalog"}))
        .await;
    assert_eq!(
        scope_help.stdout,
        scope_describe["data"]["help"].as_str().unwrap()
    );

    // A02: all command scopes; unavailable commands are never candidates.
    let (_, all_scopes) = http
        .get("/api/commands/v1/catalog?availableOnly=false&limit=50")
        .await;
    evidence.record("A02.scopes", "http", all_scopes.clone());
    let items = &all_scopes["data"]["items"];
    assert_eq!(ids(items), ADR_SCOPES.map(str::to_owned).to_vec());
    for scope in items.as_array().unwrap() {
        let (_, index) = http
            .invoke("catalog.describe", 1, json!({"scope": scope["id"]}))
            .await;
        let index = &index["data"]["scope"];
        assert!(
            !index["resourceBoundary"].as_str().unwrap().is_empty(),
            "{index}"
        );
        assert!(
            !index["neighbors"].as_array().unwrap().is_empty(),
            "{index}"
        );
        assert!(
            !index["routingExamples"].as_array().unwrap().is_empty(),
            "{index}"
        );
    }
    let (_, default_scopes) = http.get("/api/commands/v1/catalog").await;
    assert_eq!(
        ids(&default_scopes["data"]["items"]),
        [
            "catalog",
            "files",
            "workspace",
            "exec",
            "execution",
            "artifact",
            "project",
            "coding_agent",
            "environment",
            "system",
            "machine"
        ]
    );
    let (_, exec_default) = http.get("/api/commands/v1/catalog?scope=exec").await;
    assert_eq!(
        ids(&exec_default["data"]["items"]),
        ["exec.task"],
        "{exec_default}"
    );
    let (_, exec_all) = http
        .get("/api/commands/v1/catalog?scope=exec&availableOnly=false")
        .await;
    evidence.record("A02.exec", "http", exec_all.clone());
    for command in exec_all["data"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|command| command["id"] != "exec.task")
    {
        assert_eq!(command["availability"], "backend_unavailable", "{command}");
        assert_eq!(
            command["unavailableReason"], "sandbox_unavailable",
            "{command}"
        );
    }
    let (_, exec_described) = http.get("/api/commands/v1/catalog/exec.process").await;
    assert_eq!(
        exec_described["data"]["availability"],
        "backend_unavailable"
    );
    assert_eq!(exec_described["data"]["candidate"], Value::Null);
    let (status, exec_invoked) = http
        .invoke(
            "exec.process",
            1,
            json!({"workspaceId": "w", "argv": ["true"], "mode": "oneshot"}),
        )
        .await;
    evidence.record(
        "A02.exec",
        "http",
        json!({"status": status, "body": exec_invoked}),
    );
    assert_eq!(status, 503);
    assert_error(&exec_invoked, "sandbox_unavailable");
    let exec_file = home.join("exec-args.json");
    std::fs::write(
        &exec_file,
        r#"{"workspaceId":"w","argv":["true"],"mode":"oneshot"}"#,
    )
    .unwrap();
    let args = [
        "exec",
        "process",
        "--args-file",
        exec_file.to_str().unwrap(),
    ];
    let exec_cli = cli(home, &args).await;
    evidence.cli("A02.exec", &args, &exec_cli);
    assert_eq!(exec_cli.code, 7, "{}", exec_cli.stdout);
    assert_error(&exec_cli.envelope(), "sandbox_unavailable");
    let tool_exec = agent
        .call(json!({"commandId": "exec.process", "contractVersion": 1, "arguments": {"workspaceId": "w", "argv": ["true"], "mode": "oneshot"}}))
        .await;
    evidence.record("A02.exec", "tool", tool_exec.clone());
    assert_error(&tool_exec, "sandbox_unavailable");
    let (status, reserved) = http.invoke("system.configure", 1, json!({})).await;
    evidence.record(
        "A02.reserved",
        "http",
        json!({"status": status, "body": reserved}),
    );
    assert_eq!(status, 404);
    assert_error(&reserved, "command_unavailable");
    let args = ["system", "stop"];
    let reserved_cli = cli(home, &args).await;
    evidence.cli("A02.reserved", &args, &reserved_cli);
    assert_eq!(reserved_cli.code, 2);
    assert_error(&reserved_cli.envelope(), "command_unavailable");

    // Caller-scoped visibility with a registry-wide hash.
    let (_, operator_system) = http
        .get("/api/commands/v1/catalog?scope=system&availableOnly=false")
        .await;
    let tool_system = agent
        .call(json!({"commandId": "catalog.list", "contractVersion": 1, "arguments": {"scope": "system", "availableOnly": false}}))
        .await;
    evidence.record("A02.visibility", "http", operator_system.clone());
    evidence.record("A02.visibility", "tool", tool_system.clone());
    let operator_ids: BTreeSet<String> =
        ids(&operator_system["data"]["items"]).into_iter().collect();
    let agent_ids: BTreeSet<String> = ids(&tool_system["data"]["items"]).into_iter().collect();
    assert!(operator_ids.contains("system.configure") && operator_ids.contains("system.stop"));
    assert!(!agent_ids.contains("system.configure") && !agent_ids.contains("system.stop"));
    assert!(agent_ids.contains("system.health") && agent_ids.contains("system.status"));
    assert_eq!(
        operator_system["data"]["catalogHash"],
        tool_system["data"]["catalogHash"]
    );
    assert_ne!(
        operator_system["data"]["viewHash"],
        tool_system["data"]["viewHash"]
    );
    let tool_hidden = agent
        .call(json!({"commandId": "catalog.describe", "contractVersion": 1, "arguments": {"commandId": "system.configure"}}))
        .await;
    assert_error(&tool_hidden, "unknown_command");
    let tool_hidden_invoke = agent
        .call(json!({"commandId": "system.stop", "contractVersion": 1, "arguments": {}}))
        .await;
    assert_error(&tool_hidden_invoke, "unknown_command");

    // Stable pagination within a view; another view's cursor is a typed error.
    let mut paged = Vec::new();
    let mut next = String::from("/api/commands/v1/catalog?availableOnly=false&limit=5");
    loop {
        let (status, page) = http.get(&next).await;
        assert_eq!(status, 200, "{page}");
        paged.extend(ids(&page["data"]["items"]));
        match page["data"]["nextCursor"].as_str() {
            Some(cursor) => {
                next =
                    format!("/api/commands/v1/catalog?availableOnly=false&limit=5&cursor={cursor}")
            }
            None => break,
        }
    }
    assert_eq!(paged, ADR_SCOPES.map(str::to_owned).to_vec());
    let (_, first_page) = http
        .get("/api/commands/v1/catalog?scope=system&availableOnly=false&limit=1")
        .await;
    let operator_cursor = first_page["data"]["nextCursor"]
        .as_str()
        .expect("cursor")
        .to_owned();
    let foreign = agent
        .call(json!({"commandId": "catalog.list", "contractVersion": 1, "arguments": {"scope": "system", "availableOnly": false, "limit": 1, "cursor": operator_cursor}}))
        .await;
    evidence.record("A02.cursor", "tool", foreign.clone());
    assert_error(&foreign, "cursor_expired");
    let (status, bogus) = http.get("/api/commands/v1/catalog?cursor=nonsense").await;
    assert_eq!(status, 400);
    assert_error(&bogus, "invalid_arguments");

    // Incompatible versions and closed inputs.
    let (status, version) = http.invoke("system.health", 2, json!({})).await;
    assert_eq!(status, 400);
    assert_error(&version, "unsupported_contract_version");
    let (status, described_version) = http
        .get("/api/commands/v1/catalog/system.health?contractVersion=9")
        .await;
    assert_eq!(status, 400);
    assert_error(&described_version, "unsupported_contract_version");
    let tool_version = agent
        .call(json!({"commandId": "system.health", "contractVersion": 2, "arguments": {}}))
        .await;
    assert_error(&tool_version, "unsupported_contract_version");
    let (status, protocol) = http
        .post(
            "/api/commands/v1/invoke",
            &json!({"protocolVersion": 2, "commandId": "system.health", "contractVersion": 1, "requestId": "r-proto", "arguments": {}}),
        )
        .await;
    assert_eq!(status, 400);
    assert_error(&protocol, "unsupported_protocol_version");
    for (arguments, case) in [
        (json!({"bogus": true}), "unknown argument"),
        (json!({"limit": -1}), "negative limit"),
        (json!({"limit": 51}), "limit above bound"),
        (json!({"availableOnly": "yes"}), "wrong type"),
    ] {
        let (status, rejected) = http.invoke("catalog.list", 1, arguments).await;
        assert_eq!(status, 400, "{case}: {rejected}");
        assert_error(&rejected, "invalid_arguments");
    }
    let (status, extra_field) = http
        .post(
            "/api/commands/v1/invoke",
            &json!({"protocolVersion": 1, "commandId": "system.health", "contractVersion": 1, "requestId": "r-extra", "arguments": {}, "role": "operator"}),
        )
        .await;
    assert_eq!(status, 400, "{extra_field}");
    assert_error(&extra_field, "invalid_arguments");
    let (status, malformed) = http
        .send(
            "POST",
            "/api/commands/v1/invoke",
            Some(b"{not json".to_vec()),
        )
        .await;
    assert_eq!(status, 400, "{malformed}");
    assert_error(&malformed, "invalid_arguments");
    let (status, unknown) = http.invoke("files.teleport", 1, json!({})).await;
    assert_eq!(status, 404);
    assert_error(&unknown, "unknown_command");
    let args = ["catalog", "list", "--task-id", "task-unknown"];
    let task = cli(home, &args).await;
    evidence.cli("A01.task", &args, &task);
    assert_eq!(task.code, 4, "{}", task.stdout);
    assert_error(&task.envelope(), "task_not_found");

    // CLI: --args-file content equals typed flags; conflicts rejected locally.
    let args_file = home.join("list-args.json");
    std::fs::write(&args_file, r#"{"scope":"system","availableOnly":false}"#).unwrap();
    let from_file = cli(
        home,
        &[
            "catalog",
            "list",
            "--args-file",
            args_file.to_str().unwrap(),
        ],
    )
    .await;
    let typed = cli(
        home,
        &[
            "catalog",
            "list",
            "--scope",
            "system",
            "--available-only",
            "false",
        ],
    )
    .await;
    assert_eq!(from_file.code, 0, "{}", from_file.stderr);
    assert_eq!(stable_(&from_file.envelope()), stable_(&typed.envelope()));
    let args = [
        "catalog",
        "list",
        "--scope",
        "exec",
        "--args-file",
        args_file.to_str().unwrap(),
    ];
    let conflict = cli(home, &args).await;
    evidence.cli("A01.cli-input", &args, &conflict);
    assert_eq!(conflict.code, 2);
    assert_error(&conflict.envelope(), "invalid_arguments");
    let unknown_flag = cli(home, &["catalog", "list", "--nope", "x"]).await;
    assert_eq!(unknown_flag.code, 2);
    assert_error(&unknown_flag.envelope(), "invalid_arguments");

    // Local input errors never reach a transport; no server means exit 7.
    let offline_dir = tempfile::tempdir().expect("offline home");
    let offline = offline_dir.path();
    write_home(offline, free_port(), true, SECRET, None);
    let bad_json = offline.join("bad.json");
    std::fs::write(&bad_json, "{not json").unwrap();
    for (args, code) in [
        (
            vec![
                "catalog",
                "list",
                "--scope",
                "exec",
                "--args-file",
                args_file.to_str().unwrap(),
            ],
            2,
        ),
        (
            vec!["catalog", "list", "--args-file", "/nonexistent/args.json"],
            2,
        ),
        (
            vec!["catalog", "list", "--args-file", bad_json.to_str().unwrap()],
            2,
        ),
        (vec!["catalog", "list", "--limit", "many"], 2),
        (vec!["catalog", "list"], 7),
    ] {
        let out = cli(offline, &args).await;
        evidence.cli("A01.cli-offline", &args, &out);
        assert_eq!(out.code, code, "{args:?}: {}", out.stdout);
        let envelope = out.envelope();
        if code == 7 {
            assert_eq!(envelope["status"], "unknown", "{envelope}");
            assert_eq!(
                envelope["error"]["code"], "transport_unavailable",
                "{envelope}"
            );
        } else {
            assert_error(&envelope, "invalid_arguments");
        }
    }

    // Wrong operator credential is an authority refusal.
    let wrong_dir = tempfile::tempdir().expect("wrong-secret home");
    write_home(
        wrong_dir.path(),
        port,
        true,
        "not-the-operator-secret",
        None,
    );
    let wrong = cli(wrong_dir.path(), &["system", "health"]).await;
    evidence.cli("A01.auth", &["system", "health"], &wrong);
    assert_eq!(wrong.code, 3, "{}", wrong.stdout);
    assert_error(&wrong.envelope(), "unauthenticated");

    // The wire carries parsed arguments; the full exit mapping.
    let bodies: Requests = Arc::default();
    let capture_base = serve(
        Router::new()
            .route("/api/commands/v1/invoke", any(capture))
            .with_state(bodies.clone()),
    )
    .await;
    let capture_port: u16 = capture_base.rsplit(':').next().unwrap().parse().unwrap();
    let capture_dir = tempfile::tempdir().expect("capture home");
    write_home(capture_dir.path(), capture_port, true, SECRET, None);
    let wire_file = capture_dir.path().join("wire-args.json");
    std::fs::write(&wire_file, r#"{"scope":"wire-check"}"#).unwrap();
    let wire = cli(
        capture_dir.path(),
        &[
            "catalog",
            "list",
            "--args-file",
            wire_file.to_str().unwrap(),
        ],
    )
    .await;
    assert_eq!(wire.code, 0, "{}", wire.stdout);
    let sent = bodies
        .lock()
        .unwrap()
        .last()
        .cloned()
        .expect("captured body");
    evidence.record("A01.wire", "cli", sent.clone());
    assert_eq!(sent["arguments"], json!({"scope": "wire-check"}));
    assert!(!sent.to_string().contains("wire-args.json"), "{sent}");
    for (scope, code, error) in [
        ("pending", 6, None),
        ("failing", 5, Some("execution_failed")),
        ("plain401", 3, Some("unauthenticated")),
        ("plain502", 7, Some("transport_unavailable")),
    ] {
        let out = cli(capture_dir.path(), &["catalog", "list", "--scope", scope]).await;
        evidence.cli(
            "A01.exit-mapping",
            &["catalog", "list", "--scope", scope],
            &out,
        );
        assert_eq!(out.code, code, "{scope}: {}", out.stdout);
        let envelope = out.envelope();
        if let Some(error) = error {
            assert_eq!(envelope["error"]["code"], error, "{envelope}");
        }
    }

    // Command routes need operator authentication even with HMAC off; the
    // compiled registry hash is identical on another runtime.
    let open_dir = tempfile::tempdir().expect("hmac-off home");
    let open_port = free_port();
    let open_config = write_home(open_dir.path(), open_port, false, SECRET, None);
    start_server(open_dir.path(), open_config).await;
    let open = Http::new(open_port, None);
    let (status, anonymous) = open.get("/api/commands/v1/catalog").await;
    evidence.record(
        "A01.auth",
        "http",
        json!({"status": status, "body": anonymous}),
    );
    assert_eq!(status, 401, "{anonymous}");
    assert_error(&anonymous, "unauthenticated");
    let (status, anonymous_invoke) = open.invoke("system.health", 1, json!({})).await;
    assert_eq!(status, 401);
    assert_error(&anonymous_invoke, "unauthenticated");

    let second_dir = tempfile::tempdir().expect("second home");
    let second_port = free_port();
    let second_config = write_home(
        second_dir.path(),
        second_port,
        true,
        "second-runtime-secret",
        None,
    );
    start_server(second_dir.path(), second_config).await;
    let (_, second_scopes) = Http::new(second_port, Some("second-runtime-secret"))
        .get("/api/commands/v1/catalog?availableOnly=false&limit=50")
        .await;
    assert_eq!(
        second_scopes["data"]["catalogHash"],
        all_scopes["data"]["catalogHash"]
    );
    assert_eq!(
        second_scopes["data"]["viewHash"],
        all_scopes["data"]["viewHash"]
    );

    // Redaction: no credential appears anywhere in the evidence.
    let transcript = serde_json::to_string(&evidence.events).unwrap();
    for canary in [SECRET, PROVIDER_KEY] {
        assert!(!transcript.contains(canary), "{canary} leaked");
    }

    write_evidence(&evidence, &all_scopes["data"]);
}

fn stable_(envelope: &Value) -> Value {
    support::stable(envelope, &VOLATILE)
}

fn write_evidence(evidence: &Evidence, catalog: &Value) {
    let manifest = json!({
        "scenario": "H03 command discovery (A01, A02)",
        "commit": head_commit(),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "backends": {"process_supervisor": "sandbox_unavailable", "script_worker": "sandbox_unavailable"},
        "model": "recorded OpenAI-compatible stream (no live inference)",
        "catalogVersion": catalog["catalogVersion"],
        "catalogHash": catalog["catalogHash"],
        "operatorViewHash": catalog["viewHash"],
        "runtimeHome": "disposable tempdir, removed after the test",
        "events": evidence.events.len(),
    });
    support::write_evidence(
        "command_discovery",
        &manifest,
        &evidence.events,
        "cargo test -p rushdino-cli --test it command_discovery:: -- --nocapture\n",
        &[],
    );
}
