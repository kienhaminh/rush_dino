//! Real CLI/catalog/HTTP persistence boundaries. Only the unavailable provider and a lost
//! transport response are doubles; Task mutations, Run admission and restart use real owners.
use std::{
    path::Path,
    sync::{Arc, Mutex},
};

use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::post,
    Router,
};
use rushdino_agent::runtime::AssistantRunParams;
use serde_json::{json, Value};

use crate::support::{
    assert_error, cli, free_port, head_commit, serve, start_isolated_server, start_server,
    write_evidence, write_home, Evidence, Http,
};

const SECRET: &str = "unified-management-test-secret";

async fn call(home: &Path, ev: &mut Evidence, case: &str, args: &[&str], code: i32) -> Value {
    let out = cli(home, args).await;
    ev.cli(case, args, &out);
    assert_eq!(out.code, code, "{case}: {} {}", out.stdout, out.stderr);
    out.envelope()
}

fn replay(original: &Value, repeated: &Value) {
    assert_eq!(repeated["replayed"], true, "{repeated}");
    for key in [
        "commandId",
        "contractVersion",
        "requestId",
        "status",
        "data",
    ] {
        assert_eq!(original[key], repeated[key], "replay changed {key}");
    }
}

fn save(name: &str, ev: &Evidence) {
    let transcript = ev.transcript();
    for secret in [SECRET, crate::support::PROVIDER_KEY] {
        assert!(
            !transcript.contains(secret),
            "credential leaked into evidence"
        );
    }
    write_evidence(
        name,
        &json!({"commit":head_commit(), "model":"unavailable loopback provider; no paid inference", "events":ev.events.len()}),
        &ev.events,
        "cargo test -p rushdino-cli --test it unified_management:: -- --nocapture\n",
        &[],
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn task_mutations_replay_across_restart_and_deleted_tasks_stay_hidden() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let workspace = tempfile::tempdir().unwrap();
    let port = free_port();
    let config = write_home(home, port, SECRET, Some("http://127.0.0.1:9"));
    let mut server = start_isolated_server(home, config.clone()).await;
    let http = Http::new(port, Some(SECRET));
    let mut ev = Evidence::default();
    let (status, project) = http
        .post(
            "/api/projects",
            &json!({"name":"Management fixture", "path":workspace.path()}),
        )
        .await;
    assert_eq!(status, 201, "{project}");
    let project = project["id"].as_str().unwrap();
    let create = [
        "task",
        "create",
        "--project-id",
        project,
        "--title",
        "Original draft",
        "--request",
        "Review the offline harness",
        "--criterion",
        "Evidence is recorded",
        "--expected-version",
        "0",
        "--request-id",
        "create-stable",
    ];
    let original = call(home, &mut ev, "create", &create, 0).await;
    let id = original["data"]["id"].as_str().unwrap().to_owned();
    assert_eq!(original["status"], "succeeded");
    assert_eq!(original["replayed"], false);
    assert_eq!(
        original["data"],
        json!({"id":id,"title":"Original draft","state":"draft","version":0})
    );
    replay(
        &original,
        &call(home, &mut ev, "create-replay", &create, 0).await,
    );
    server.stop().await;
    server = start_isolated_server(home, config.clone()).await;
    replay(
        &original,
        &call(home, &mut ev, "create-restart-replay", &create, 0).await,
    );

    let other = call(
        home,
        &mut ev,
        "other-target",
        &[
            "task",
            "create",
            "--project-id",
            project,
            "--title",
            "Other draft",
            "--request",
            "Keep this unchanged",
            "--criterion",
            "No mutation",
            "--request-id",
            "create-other",
        ],
        0,
    )
    .await;
    let other_id = other["data"]["id"].as_str().unwrap();
    let update = [
        "task",
        "update",
        "--id",
        &id,
        "--expected-version",
        "0",
        "--title",
        "Updated draft",
        "--request-id",
        "update-stable",
    ];
    let updated = call(home, &mut ev, "update", &update, 0).await;
    assert_eq!(
        updated["data"],
        json!({"id":id,"title":"Updated draft","state":"draft","version":1})
    );
    replay(
        &updated,
        &call(home, &mut ev, "update-replay", &update, 0).await,
    );
    server.stop().await;
    server = start_isolated_server(home, config.clone()).await;
    replay(
        &updated,
        &call(home, &mut ev, "update-restart-replay", &update, 0).await,
    );

    // Exercise both caller-local journal rejection and server admission (HTTP bypasses the journal).
    let mut changed_cli = update;
    changed_cli[7] = "Unexpected title";
    let conflict = call(home, &mut ev, "journal-conflict", &changed_cli, 4).await;
    assert_error(&conflict, "request_conflict");
    for (case, arguments) in [
        (
            "changed-payload",
            json!({"id":id,"expectedVersion":0,"title":"Unexpected title"}),
        ),
        (
            "changed-precondition",
            json!({"id":id,"expectedVersion":1,"title":"Updated draft"}),
        ),
        (
            "changed-target",
            json!({"id":other_id,"expectedVersion":0,"title":"Updated draft"}),
        ),
    ] {
        let (status, refused) = http
            .post(
                "/api/commands/v1/invoke",
                &json!({
                    "protocolVersion":1,"commandId":"task.update","contractVersion":1,
                    "requestId":"update-stable","arguments":arguments,
                }),
            )
            .await;
        ev.record(case, "http", json!({"status":status,"body":refused}));
        assert_eq!(status, 409, "{case}: {refused}");
        assert_error(&refused, "request_conflict");
    }
    let before = call(
        home,
        &mut ev,
        "before-stale-version",
        &["task", "get", "--id", &id],
        0,
    )
    .await;
    let stale = call(
        home,
        &mut ev,
        "stale-update",
        &[
            "task",
            "update",
            "--id",
            &id,
            "--expected-version",
            "0",
            "--request",
            "Must not persist",
            "--request-id",
            "stale-update",
        ],
        4,
    )
    .await;
    assert_error(&stale, "version_conflict");
    let stale = call(
        home,
        &mut ev,
        "stale-delete",
        &[
            "task",
            "delete",
            "--id",
            &id,
            "--expected-version",
            "0",
            "--request-id",
            "stale-delete",
        ],
        4,
    )
    .await;
    assert_error(&stale, "version_conflict");
    let after = call(
        home,
        &mut ev,
        "after-stale-version",
        &["task", "get", "--id", &id],
        0,
    )
    .await;
    assert_eq!(
        after["data"], before["data"],
        "failed mutation changed persisted definition"
    );
    assert_eq!(after["data"]["title"], "Updated draft");
    assert_eq!(after["data"]["version"], 1);
    assert_eq!(after["data"]["request"], "Review the offline harness");
    assert_eq!(after["data"]["criteria"], json!(["Evidence is recorded"]));
    let untouched = call(
        home,
        &mut ev,
        "other-unchanged",
        &["task", "get", "--id", other_id],
        0,
    )
    .await;
    assert_eq!(untouched["data"]["title"], "Other draft");
    assert_eq!(untouched["data"]["version"], 0);

    let delete = [
        "task",
        "delete",
        "--id",
        &id,
        "--expected-version",
        "1",
        "--request-id",
        "delete-stable",
    ];
    let deleted = call(home, &mut ev, "delete", &delete, 0).await;
    assert_eq!(deleted["data"], json!({"id":id,"deleted":true,"version":2}));
    replay(
        &deleted,
        &call(home, &mut ev, "delete-replay", &delete, 0).await,
    );
    server.stop().await;
    server = start_isolated_server(home, config).await;
    let missing = call(
        home,
        &mut ev,
        "hidden-get",
        &["task", "get", "--id", &id],
        4,
    )
    .await;
    assert_error(&missing, "not_found");
    let list = call(
        home,
        &mut ev,
        "hidden-list",
        &["task", "list", "--project-id", project],
        0,
    )
    .await;
    assert_eq!(
        list["data"]["items"],
        json!([other["data"].clone()]),
        "delete leaked or replay created extra Tasks"
    );
    replay(
        &deleted,
        &call(home, &mut ev, "hidden-delete-restart-replay", &delete, 0).await,
    );
    let (status, runs) = http.get("/api/runs").await;
    assert_eq!(status, 200, "{runs}");
    assert_eq!(
        runs["items"],
        json!([]),
        "draft management started model execution"
    );
    ev.record("no-execution", "http", runs);
    server.stop().await;
    save("unified_management_tasks", &ev);
}

type LostResponse = (String, Arc<Mutex<Option<Value>>>);

/// Forward the real signed request, then lose only its response at the external transport seam.
async fn lose_response(
    State((upstream, captured)): State<LostResponse>,
    headers: HeaderMap,
    body: Bytes,
) -> (StatusCode, &'static str) {
    let response = reqwest::Client::new()
        .post(format!("{upstream}/api/commands/v1/invoke"))
        .headers(headers)
        .body(body)
        .send()
        .await
        .expect("forward request");
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    let admission = response.json().await.expect("admission response");
    *captured.lock().unwrap() = Some(admission);
    (StatusCode::BAD_GATEWAY, "upstream response lost")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lost_run_admission_replays_queued_handle_after_failed_work_and_restart() {
    let provider = serve(
        Router::new().fallback(|| async { (StatusCode::SERVICE_UNAVAILABLE, "offline provider") }),
    )
    .await;
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let port = free_port();
    let config = write_home(home, port, SECRET, Some(&provider));
    let mut server = start_isolated_server(home, config.clone()).await;
    let http = Http::new(port, Some(SECRET));
    let captured = Arc::new(Mutex::new(None));
    let proxy = serve(
        Router::new()
            .route("/api/commands/v1/invoke", post(lose_response))
            .with_state((format!("http://127.0.0.1:{port}"), captured.clone())),
    )
    .await;
    let proxy_port = proxy.rsplit(':').next().unwrap().parse().unwrap();
    let client = tempfile::tempdir().unwrap();
    write_home(client.path(), proxy_port, SECRET, None);
    let args = [
        "run",
        "start",
        "--conversation-id",
        "desktop",
        "--message",
        "Offline replay test",
        "--request-id",
        "run-stable",
    ];
    let mut ev = Evidence::default();
    let lost = call(client.path(), &mut ev, "lost-response", &args, 7).await;
    assert_eq!(lost["status"], "unknown", "{lost}");
    assert_eq!(lost["data"], Value::Null);
    assert_eq!(lost["error"]["code"], "transport_unavailable");
    assert_eq!(lost["error"]["recovery"], "inspect_state");
    let original = captured
        .lock()
        .unwrap()
        .clone()
        .expect("durable admission was forwarded");
    ev.record("actual-admission", "proxy-upstream", original.clone());
    let id = original["data"]["run"]["id"].as_str().unwrap();
    assert_eq!(original["status"], "accepted");
    assert_eq!(original["replayed"], false);
    assert_eq!(
        original["data"],
        json!({"run":{"id":id,"state":"queued","outcome":"pending","error":null}})
    );

    // Repair transport only, preserving the client's durable journal and request identity.
    write_home(client.path(), port, SECRET, None);
    let failed = call(
        client.path(),
        &mut ev,
        "wait-provider-failure",
        &[
            "run",
            "wait",
            "--id",
            id,
            "--until",
            "terminal",
            "--timeout-ms",
            "60000",
        ],
        0,
    )
    .await;
    assert_eq!(
        failed["status"], "succeeded",
        "observation succeeds even when work fails"
    );
    assert_eq!(failed["data"]["run"]["state"], "failed");
    assert_eq!(failed["data"]["run"]["outcome"], "failure");
    assert_eq!(
        failed["data"]["run"]["error"],
        "Run execution reported an error."
    );
    replay(
        &original,
        &call(client.path(), &mut ev, "failed-start-replay", &args, 6).await,
    );
    for until in ["actionable", "terminal"] {
        let observed = call(
            client.path(),
            &mut ev,
            "zero-timeout-failed",
            &[
                "run",
                "wait",
                "--id",
                id,
                "--until",
                until,
                "--timeout-ms",
                "0",
            ],
            0,
        )
        .await;
        assert_eq!(observed["status"], "succeeded");
        assert_eq!(observed["data"], failed["data"]);
    }
    let get = call(
        client.path(),
        &mut ev,
        "get-failed",
        &["run", "get", "--id", id],
        0,
    )
    .await;
    assert_eq!(get["data"], failed["data"]);
    let (status, detail) = http.get(&format!("/api/runs/{id}")).await;
    assert_eq!(status, 200, "{detail}");
    assert_eq!(detail["snapshot"]["conversationId"], "desktop");
    server.stop().await;
    server = start_isolated_server(home, config).await;
    replay(
        &original,
        &call(client.path(), &mut ev, "start-restart-replay", &args, 6).await,
    );
    let (status, runs) = http.get("/api/runs").await;
    assert_eq!(status, 200, "{runs}");
    let items = runs["items"].as_array().unwrap();
    assert_eq!(
        items.len(),
        1,
        "reconciliation started duplicate work: {runs}"
    );
    assert_eq!(items[0]["id"], id);
    ev.record("single-durable-run", "http", runs);
    server.stop().await;
    save("unified_management_run_replay", &ev);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn zero_timeout_observes_pending_and_actionable_without_aborting_work() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let port = free_port();
    let config = write_home(home, port, SECRET, Some("http://127.0.0.1:9"));
    let server = start_server(home, config).await;
    let runtime = rushdino_agent::AgentRuntime::new(server.state.pool());
    // Public admission API creates a queued Run without an executing provider future or race.
    runtime
        .insert_assistant_run(
            "observable",
            AssistantRunParams {
                session_id: "observation-fixture",
                conversation_id: "desktop",
                title: "Observation fixture",
                input_text: "No inference",
                provider: "offline",
                model: "offline",
                fallback_profile_id: None,
                origin: Default::default(),
                parent_session_id: None,
                parent_run_id: None,
                selected_skills: &[],
            },
        )
        .await
        .unwrap();
    let mut ev = Evidence::default();
    let get = call(
        home,
        &mut ev,
        "get-queued",
        &["run", "get", "--id", "observable"],
        0,
    )
    .await;
    assert_eq!(get["status"], "succeeded");
    assert_eq!(get["data"]["run"]["state"], "queued");
    for until in ["actionable", "terminal"] {
        let waiting = call(
            home,
            &mut ev,
            "deadline-queued",
            &[
                "run",
                "wait",
                "--id",
                "observable",
                "--until",
                until,
                "--timeout-ms",
                "0",
            ],
            6,
        )
        .await;
        assert_eq!(waiting["status"], "accepted");
        assert_eq!(waiting["data"], get["data"]);
    }
    runtime
        .mark_awaiting_input("observable", "ask_user")
        .await
        .unwrap();
    let actionable = call(
        home,
        &mut ev,
        "actionable-input",
        &[
            "run",
            "wait",
            "--id",
            "observable",
            "--until",
            "actionable",
            "--timeout-ms",
            "0",
        ],
        0,
    )
    .await;
    assert_eq!(actionable["status"], "succeeded");
    assert_eq!(actionable["data"]["run"]["state"], "awaiting_input");
    assert_eq!(actionable["data"]["run"]["outcome"], "pending");
    let terminal = call(
        home,
        &mut ev,
        "terminal-still-pending",
        &[
            "run",
            "wait",
            "--id",
            "observable",
            "--until",
            "terminal",
            "--timeout-ms",
            "0",
        ],
        6,
    )
    .await;
    assert_eq!(terminal["status"], "accepted");
    assert_eq!(terminal["data"], actionable["data"]);
    let default = call(
        home,
        &mut ev,
        "default-is-actionable",
        &["run", "wait", "--id", "observable", "--timeout-ms", "0"],
        0,
    )
    .await;
    assert_eq!(default["data"], actionable["data"]);
    assert_eq!(
        runtime.get_run("observable").await.unwrap().state,
        rushdino_agent::RunState::AwaitingInput
    );
    server.stop().await;
    save("unified_management_run_observation", &ev);
}
